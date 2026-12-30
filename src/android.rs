//! Entrées JNI. Le moteur survit aux recréations de l'activité Android.
use super::*;
use jni::{
    Env, EnvUnowned,
    errors::ThrowRuntimeExAndDefault,
    jni_sig, jni_str,
    objects::{Global, JByteArray, JClass, JObject, JString, JValue},
};
use std::sync::OnceLock;
use tokio::runtime::Runtime;

struct Engine {
    rt: Runtime,
    app: App,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();
static EXPORTS: OnceLock<tokio::sync::Notify> = OnceLock::new();

pub(super) fn legacy_enabled() -> bool {
    EXPORTS.get().is_some()
}

pub(super) fn wake_exports() {
    if let Some(notify) = EXPORTS.get() {
        notify.notify_one();
    }
}

static CONTEXT: OnceLock<Global<JObject<'static>>> = OnceLock::new();

fn initialize(
    env: &mut Env,
    class: JClass,
    context: JObject,
    root: PathBuf,
    public: PathBuf,
    legacy: bool,
) -> Result<()> {
    ensure!(ENGINE.get().is_none(), "Filiroh est déjà lancé.");
    let vm = env.get_java_vm()?;
    let global = env.new_global_ref(&context)?;
    rustls_platform_verifier::android::init_with_env(env, context)?;
    if CONTEXT.set(global).is_ok() {
        // SAFETY: la VM Android et la référence globale à l'application restent
        // valides pendant toute la durée du processus, y compris après rotation.
        unsafe {
            iroh::dns::install_android_jni_context(
                vm.get_raw().cast(),
                CONTEXT.get().unwrap().as_raw().cast(),
            );
        }
    }
    archives::set_android_root(&root)?;
    let profile = root.join("Profil");
    let (db, key) = db::open(&profile, |data, encrypt| {
        let bytes = env.byte_array_from_slice(data)?;
        let result = env
            .call_static_method(
                &class,
                jni_str!("protect"),
                jni_sig!("([BZ)[B"),
                &[JValue::Object(bytes.as_ref()), JValue::Bool(encrypt)],
            )?
            .l()?;
        let result = env.cast_local::<JByteArray>(result)?;
        Ok(env.convert_byte_array(&result)?)
    })?;
    purge_selections(&root, &db)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    if legacy {
        ensure!(
            public.as_os_str().is_empty(),
            "Mode de stockage incompatible."
        );
        android_saves::install(&db)?;
        EXPORTS.get_or_init(tokio::sync::Notify::new);
    }
    let downloads = if public.as_os_str().is_empty() {
        root.join("Recus")
    } else {
        archives::set_downloads(&public)?;
        public
    };
    let app = rt.block_on(App::start(profile, downloads, db, key))?;
    ENGINE
        .set(Engine { rt, app })
        .map_err(|_| anyhow::anyhow!("Filiroh est déjà lancé."))
}

// Ne retirer que nos copies d'importation sans référence active au démarrage.
// Les envois de groupe peuvent rester disponibles après un premier téléchargement.
fn purge_selections(root: &std::path::Path, db: &Db) -> Result<()> {
    let dir = root.join("EnvoisAndroid");
    let Ok(items) = std::fs::read_dir(&dir) else {
        return Ok(());
    };
    let active = db.0.prepare(
        "SELECT path FROM messages WHERE mine=1 AND path IS NOT NULL AND status IN ('preparing','failed','queued','offered')
         UNION SELECT path FROM room_posts WHERE mine=1 AND path IS NOT NULL AND revoked=0"
    )?.query_map([], |r| r.get::<_,String>(0).map(PathBuf::from))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for entry in items.flatten() {
        let path = entry.path();
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("selection-")
            && entry.file_type().is_ok_and(|t| t.is_dir())
            && !active.iter().any(|source| source.starts_with(&path))
        {
            let _ = std::fs::remove_dir_all(path);
        }
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_fr_doniprod_filiroh_Bridge_init<'a>(
    mut unowned: EnvUnowned<'a>,
    class: JClass<'a>,
    context: JObject<'a>,
    root: JString<'a>,
    public: JString<'a>,
    legacy: jni::sys::jboolean,
) -> JString<'a> {
    unowned
        .with_env(|env| -> jni::errors::Result<_> {
            let error = initialize(
                env,
                class,
                context,
                PathBuf::from(root.to_string()),
                PathBuf::from(public.to_string()),
                legacy,
            )
            .err();
            env.new_string(error.map_or_else(String::new, |e| format!("{e:#}")))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

// Appelé uniquement par le travailleur Android 8 à 10. Ni attente active,
// ni transaction ouverte durant la copie vers le fournisseur de documents.
fn wait_for_save(previous: &str, name: &str) -> Result<String> {
    let engine = ENGINE.get().context("Moteur indisponible.")?;
    let wake = EXPORTS.get().context("Mode de stockage incompatible.")?;
    let mut previous = previous;
    loop {
        if let Some(job) = android_saves::next(&engine.app.0.db.lock(), previous, name)? {
            return Ok(serde_json::to_string(&job)?);
        }
        previous = "";
        engine.rt.block_on(wake.notified());
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_fr_doniprod_filiroh_Bridge_nextSave<'a>(
    mut unowned: EnvUnowned<'a>,
    _: JClass<'a>,
    previous: JString<'a>,
    name: JString<'a>,
) -> JString<'a> {
    unowned
        .with_env(|env| -> jni::errors::Result<_> {
            let item = wait_for_save(&previous.to_string(), &name.to_string());
            env.new_string(item.unwrap_or_default())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

fn reply(result: Result<Value>) -> String {
    match result {
        Ok(value) => serde_json::to_string(&(value, ())).unwrap(),
        Err(error) => serde_json::to_string(&((), error.to_string())).unwrap(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_fr_doniprod_filiroh_Bridge_command<'a>(
    mut unowned: EnvUnowned<'a>,
    _: JClass<'a>,
    input: JString<'a>,
) -> JString<'a> {
    unowned
        .with_env(|env| -> jni::errors::Result<_> {
            let result: Result<String> = (|| {
                let engine = ENGINE.get().context("Filiroh n’est pas encore prêt.")?;
                let request: Value = serde_json::from_str(&input.to_string())?;
                // Sérialiser directement la vue, sans arbre JSON intermédiaire
                // ni seconde copie de tout l’historique avant le passage JNI.
                if request["cmd"] == "state" {
                    return Ok(serde_json::to_string(&(engine.app.screen(&request)?, ()))?);
                }
                Ok(reply(engine.rt.block_on(engine.app.command(request))))
            })();
            env.new_string(result.unwrap_or_else(|e| reply(Err(e))))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_fr_doniprod_filiroh_Bridge_preparePhoto<'a>(
    mut unowned: EnvUnowned<'a>,
    _: JClass<'a>,
    path: JString<'a>,
) -> JString<'a> {
    unowned
        .with_env(|env| -> jni::errors::Result<_> {
            let result = App::prepare_photo(&PathBuf::from(path.to_string())).map(Value::String);
            env.new_string(reply(result))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_fr_doniprod_filiroh_Bridge_photo<'a>(
    mut unowned: EnvUnowned<'a>,
    _: JClass<'a>,
    hash: JString<'a>,
) -> JByteArray<'a> {
    unowned
        .with_env(|env| -> jni::errors::Result<_> {
            let bytes = ENGINE
                .get()
                .and_then(|e| e.app.photo_jpeg(&hash.to_string()).ok().flatten());
            env.byte_array_from_slice(bytes.as_deref().unwrap_or_default())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}
