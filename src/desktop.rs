//! Fenêtre Windows. Seul le document embarqué peut contacter le moteur Rust.
mod install;

use std::{
    borrow::Cow,
    fs::{self, File},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use filiroh::App;
use serde_json::{Value, json};
use tao::{
    dpi::{LogicalSize, PhysicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::{
        run_return::EventLoopExtRunReturn,
        windows::{IconExtWindows, WindowBuilderExtWindows},
    },
    window::{Icon, UserAttentionType, Window, WindowBuilder},
};
use tokio::runtime::Runtime;
use windows_sys::Win32::UI::{
    Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW},
    WindowsAndMessaging::SW_SHOWNORMAL,
};
use wry::{
    DragDropEvent, NewWindowResponse, PermissionResponse, WebContext, WebView, WebViewBuilder,
    WebViewBuilderExtWindows,
    http::{Request, Response},
};

const DOCUMENT: &str = "https://filiroh.localhost/";
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

fn asset(request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let (mime, data): (&str, &[u8]) = match (
        request.method().as_str(),
        request.uri().host(),
        request.uri().path(),
    ) {
        ("GET", Some("localhost"), "/") => ("text/html", include_bytes!("../ui/index.html")),
        ("GET", Some("localhost"), "/style.css") => ("text/css", include_bytes!("../ui/style.css")),
        ("GET", Some("localhost"), "/themes.css") => {
            ("text/css", include_bytes!("../ui/themes.css"))
        }
        ("GET", Some("localhost"), "/themes.js") => {
            ("text/javascript", include_bytes!("../ui/themes.js"))
        }
        ("GET", Some("localhost"), "/app.js") => {
            ("text/javascript", include_bytes!("../ui/app.js"))
        }
        _ => {
            return Response::builder()
                .status(404)
                .body(Cow::Borrowed(&[][..]))
                .unwrap();
        }
    };
    Response::builder()
        .header("Content-Type", format!("{mime}; charset=utf-8"))
        .header("Content-Security-Policy", CSP)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(Cow::Borrowed(data))
        .unwrap()
}

fn locations() -> Result<(PathBuf, PathBuf)> {
    let mut args = std::env::args_os().skip(1);
    if let Some(flag) = args.next() {
        let path = args.next().filter(|v| !v.is_empty());
        ensure!(
            flag == "--profile" && path.is_some() && args.next().is_none(),
            "Utilisation : Filiroh.exe [--profile <dossier>]"
        );
        let profile = std::path::absolute(path.unwrap())?;
        let downloads = profile.join("Reçus");
        return Ok((profile, downloads));
    }
    let profile = dirs::data_local_dir().context("Dossier de données local introuvable.")?;
    let downloads = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|dir| dir.join("Downloads")))
        .context("Dossier de téléchargements introuvable.")?;
    Ok((profile.join("Filiroh"), downloads.join("Filiroh")))
}

fn lock_profile(profile: &Path) -> Result<File> {
    fs::create_dir_all(profile).context("Impossible de créer le dossier du profil.")?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(profile.join("instance.lock"))
        .context("Impossible d’accéder au profil.")?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => bail!("Filiroh est déjà ouvert avec ce profil."),
        Err(fs::TryLockError::Error(e)) => Err(e).context("Impossible de verrouiller ce profil."),
    }
}

pub fn run() -> Result<()> {
    let (profile, downloads) = locations()?;
    let instance = lock_profile(&profile)?;
    let rt = Runtime::new()?;
    let app = rt
        .block_on(App::open(profile.clone(), downloads))
        .context("Impossible d’initialiser Filiroh.")?;
    let result = run_window(&rt, &app, &profile);
    rt.block_on(app.shutdown());
    drop(app);
    rt.shutdown_timeout(Duration::from_secs(3));
    // Laisser WebView2, SQLite et les connexions se fermer avant la relance.
    drop(instance);
    if let Some(update) = result? {
        let explicit = std::env::args_os().nth(1).is_some();
        update.restart(explicit.then_some(&profile))?;
    }
    Ok(())
}

enum UiEvent {
    Request(Value),
    Snapshot(u64, Result<(String, Option<u64>)>),
    Reply(u64, Result<Value>, Option<Explorer>),
    Prepared(u64, Result<install::Prepared>),
    Selected(u64, Result<Value>),
    Dragging(bool),
    Dropped(Vec<PathBuf>),
    FinishWindowDrop,
}

fn webview(
    window: &Window,
    context: &mut WebContext,
    proxy: EventLoopProxy<UiEvent>,
    app: App,
) -> Result<WebView> {
    let ipc = proxy.clone();
    WebViewBuilder::new_with_web_context(context)
        .with_background_color((250, 249, 244, 255))
        .with_devtools(false)
        .with_browser_accelerator_keys(false)
        .with_https_scheme(true)
        .with_custom_protocol("filiroh".into(), move |_, request| {
            if request.method() == "GET" && request.uri().host() == Some("localhost")
                && let Some(hash) = request.uri().path().strip_prefix("/photo/")
                && let Ok(Some(jpeg)) = app.photo_jpeg(hash)
            {
                return Response::builder()
                    .header("Content-Type","image/jpeg")
                    .header("X-Content-Type-Options","nosniff")
                    .header("Cache-Control","no-store")
                    .body(Cow::Owned(jpeg)).unwrap();
            }
            asset(request)
        })
        .with_navigation_handler(|url| url == DOCUMENT)
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_ipc_handler(move |request| {
            if request.uri() == DOCUMENT
                && let Ok(value) = serde_json::from_str(request.body())
            {
                let _ = ipc.send_event(UiEvent::Request(value));
            }
        })
        .with_drag_drop_handler(move |drag| {
            let event = match drag {
                DragDropEvent::Enter { .. } => UiEvent::Dragging(true),
                DragDropEvent::Leave => UiEvent::Dragging(false),
                DragDropEvent::Drop { paths, .. } => UiEvent::Dropped(paths),
                _ => return true,
            };
            let _ = proxy.send_event(event);
            true
        })
        .with_url("filiroh://localhost/")
        .build(window)
        .context("Impossible d’afficher Filiroh. Vérifiez que Microsoft Edge WebView2 Runtime est installé.")
}

// Une seule sélection ou un seul dépôt utilisable une fois. La page ne peut pas fournir
// librement un chemin vers un fichier de l’ordinateur.
#[derive(Default)]
struct PendingFiles(Option<(Value, Instant)>);

impl PendingFiles {
    fn authorize(&mut self, request: &Value) -> Result<()> {
        let cmd = request["cmd"].as_str().unwrap_or_default();
        if cmd == "offer"
            || (matches!(cmd, "group_send" | "room_send") && request.get("paths").is_some())
        {
            self.take(&request["paths"])?;
        }
        Ok(())
    }

    fn take(&mut self, paths: &Value) -> Result<()> {
        ensure!(
            self.0.take().is_some_and(|(files, time)| {
                files == *paths && time.elapsed() < Duration::from_secs(300)
            }),
            "Cette sélection a expiré. Choisissez à nouveau les fichiers à envoyer."
        );
        Ok(())
    }
}

fn run_window(rt: &Runtime, app: &App, profile: &Path) -> Result<Option<install::Prepared>> {
    let mut events = EventLoopBuilder::<UiEvent>::with_user_event().build();
    let mut size = LogicalSize::new(1170.0_f64, 790.0_f64);
    if let Some(monitor) = events.primary_monitor() {
        let screen = monitor.size().to_logical::<f64>(monitor.scale_factor());
        size.width = size.width.min(screen.width - 40.).max(800.);
        size.height = size.height.min(screen.height - 110.).max(580.);
    }
    let window = WindowBuilder::new()
        .with_title("Filiroh")
        .with_inner_size(size)
        .with_min_inner_size(LogicalSize::new(800, 580))
        .with_window_icon(Icon::from_resource(1, Some(PhysicalSize::new(24, 24))).ok())
        .with_taskbar_icon(Icon::from_resource(1, Some(PhysicalSize::new(64, 64))).ok())
        // Tao initialise OLE sur le fil de la fenêtre. Sans cette étape,
        // Windows refuse aussi l'inscription des cibles WebView2 de Wry.
        .with_drag_and_drop(true)
        .build(&events)
        .context("Impossible de créer la fenêtre de Filiroh.")?;
    let proxy = events.create_proxy();
    let mut context = WebContext::new(Some(profile.join("WebView2")));
    let view = webview(&window, &mut context, proxy.clone(), app.clone())?;
    install::cleanup_previous_build();
    let mut pending = PendingFiles::default();
    let mut window_drop = Vec::new();
    let mut hovering = false;
    let mut unread = None;
    let mut installing = false;
    let mut update = None;
    events.run_return(|event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *flow = ControlFlow::Exit;
            }
            // Wry livre un lot pour les fenêtres enfants. Si le dépôt
            // atteint leur fenêtre parente, Tao livre un événement par chemin
            // dans le même appel OLE. Attendre son retour avant de confirmer.
            Event::WindowEvent {
                event: WindowEvent::DroppedFile(path),
                ..
            } => {
                if window_drop.is_empty() {
                    let _ = proxy.send_event(UiEvent::FinishWindowDrop);
                }
                // Le 33ᵉ élément suffit pour refuser le lot entier.
                if window_drop.len() <= 32 {
                    window_drop.push(path);
                }
            }
            Event::UserEvent(UiEvent::FinishWindowDrop) => {
                let _ = proxy.send_event(UiEvent::Dropped(std::mem::take(&mut window_drop)));
            }
            Event::WindowEvent {
                event: event @ (WindowEvent::HoveredFile(_) | WindowEvent::HoveredFileCancelled),
                ..
            } => {
                let active = matches!(event, WindowEvent::HoveredFile(_));
                if active != hovering {
                    hovering = active;
                    let _ = view.evaluate_script(&format!("window.dragging?.({active})"));
                }
            }
            Event::UserEvent(UiEvent::Dragging(active)) => {
                hovering = active;
                let _ = view.evaluate_script(&format!("window.dragging?.({active})"));
            }
            Event::UserEvent(UiEvent::Dropped(paths)) => {
                hovering = false;
                if !(1..=32).contains(&paths.len()) {
                    pending.0 = None;
                    let _ = view.evaluate_script("window.dragging?.(false);window.onFiles?.([])");
                    return;
                }
                let folders: Vec<bool> = paths.iter().map(|p| p.is_dir()).collect();
                let flags = json!(folders);
                let files = serde_json::to_value(paths).unwrap_or_else(|_| json!([]));
                pending.0 = Some((files.clone(), Instant::now()));
                let _ = view.evaluate_script(&format!(
                    "window.dragging?.(false);window.onFiles?.({files},{flags})"
                ));
            }
            Event::UserEvent(UiEvent::Request(request)) => {
                let Some(seq) = request["seq"].as_u64() else {
                    return;
                };
                let cmd = request["cmd"].as_str().unwrap_or_default();
                if cmd == "copy" {
                    reply(&view, seq, copy(&request));
                    return;
                }
                if cmd == "open_release" {
                    reply(&view, seq, open_release(&request));
                    return;
                }
                if cmd == "install_update" {
                    if installing {
                        reply(
                            &view,
                            seq,
                            Err(anyhow::anyhow!("Installation déjà en cours.")),
                        );
                        return;
                    }
                    installing = true;
                    let app = app.clone();
                    let proxy = proxy.clone();
                    rt.spawn(async move {
                        let result = tokio::task::spawn_blocking(move || {
                            let tag = request["tag"].as_str().context("Version manquante.")?;
                            install::prepare(&app, tag)
                        })
                        .await
                        .unwrap_or_else(|_| {
                            Err(anyhow::anyhow!(
                                "Préparation de la mise à jour interrompue."
                            ))
                        });
                        let _ = proxy.send_event(UiEvent::Prepared(seq, result));
                    });
                    return;
                }
                if let Err(e) = pending.authorize(&request) {
                    reply(&view, seq, Err(e));
                    return;
                }
                let explorer = match cmd {
                    "folder" => Some(Explorer::Folder),
                    "reveal" | "room_reveal" => Some(Explorer::Select),
                    _ => None,
                };
                let group_pick = matches!(cmd, "group_pick" | "directory_pick");
                let picker = match cmd {
                    "pick" | "group_pick" => Some("Choisir les fichiers à envoyer"),
                    "directory_pick" => Some("Choisir les dossiers à envoyer"),
                    "choose_photo" => Some("Choisir ma photo de profil"),
                    "choose_folder" => Some("Choisir le dossier de téléchargement"),
                    _ => None,
                }
                .map(|title| {
                    rfd::AsyncFileDialog::new()
                        .set_title(title)
                        .set_parent(&window)
                });
                let app = app.clone();
                let proxy = proxy.clone();
                if cmd == "state" {
                    rt.spawn(async move {
                        let _ = proxy.send_event(UiEvent::Snapshot(seq, app.state_json(&request)));
                    });
                    return;
                }
                rt.spawn(async move {
                    let result = dispatch(&app, request, picker).await;
                    let event = if group_pick {
                        UiEvent::Selected(seq, result)
                    } else {
                        UiEvent::Reply(seq, result, explorer)
                    };
                    let _ = proxy.send_event(event);
                });
            }
            Event::UserEvent(UiEvent::Prepared(seq, result)) => {
                installing = false;
                let ready = result.and_then(|prepared| {
                    ensure!(
                        !app.transfers_active(),
                        "Terminez ou suspendez les transferts avant d’installer la mise à jour."
                    );
                    Ok(prepared)
                });
                match ready {
                    Ok(prepared) => {
                        update = Some(prepared);
                        reply(&view, seq, Ok(Value::Null));
                        *flow = ControlFlow::Exit;
                    }
                    Err(error) => reply(&view, seq, Err(error)),
                }
            }
            Event::UserEvent(UiEvent::Selected(seq, result)) => {
                pending.0 = result
                    .as_ref()
                    .ok()
                    .filter(|v| v.is_array())
                    .map(|files| (files.clone(), Instant::now()));
                reply(&view, seq, result);
            }
            Event::UserEvent(UiEvent::Snapshot(seq, result)) => {
                match result {
                    Ok((data, count)) => {
                        if let Some(count) = count {
                            update_unread(&window, count, &mut unread);
                        }
                        // data provient exclusivement du sérialiseur JSON du moteur.
                        let _ = view.evaluate_script(&format!("window.reply?.({seq},{data},null)"));
                    }
                    Err(e) => reply(&view, seq, Err(e)),
                }
            }
            Event::UserEvent(UiEvent::Reply(seq, result, explorer)) => {
                let result = match explorer {
                    Some(action) => result.and_then(|data| action.show(data)),
                    None => result,
                };
                reply(&view, seq, result);
            }
            _ => {}
        }
    });
    Ok(update)
}

// Le titre et la barre des tâches ne révèlent ni le nom ni le contenu.
fn update_unread(window: &Window, count: u64, last: &mut Option<u64>) {
    if *last == Some(count) {
        return;
    }
    if count == 0 {
        window.set_title("Filiroh");
        window.request_user_attention(None);
    } else {
        window.set_title(&format!("({count}) Filiroh"));
        if last.is_some_and(|previous| count > previous) {
            window.request_user_attention(Some(UserAttentionType::Informational));
        }
    }
    *last = Some(count);
}

async fn dispatch(
    app: &App,
    request: Value,
    picker: Option<rfd::AsyncFileDialog>,
) -> Result<Value> {
    if let Some(dialog) = picker {
        if request["cmd"] == "choose_photo" {
            let Some(chosen) = dialog
                .add_filter("Images", &["jpg", "jpeg", "png", "webp"])
                .pick_file()
                .await
            else {
                return Ok(Value::Null);
            };
            return Ok(json!(
                tokio::task::spawn_blocking(move || App::prepare_photo(chosen.path())).await??
            ));
        }
        if request["cmd"] == "choose_folder" {
            let peer = request["peer"].as_str().unwrap_or_default();
            let room = request["room"].as_str().unwrap_or_default();
            let current = app.download_folder(peer, room)?;
            let Some(chosen) = dialog.set_directory(current).pick_folder().await else {
                return Ok(Value::Null);
            };
            app.set_download_folder(peer, room, Some(chosen.path().to_owned()))?;
            return Ok(json!(true));
        }
        let files = if request["cmd"] == "directory_pick" {
            dialog.pick_folders().await
        } else {
            dialog.pick_files().await
        };
        let Some(files) = files else {
            return Ok(Value::Null);
        };
        let paths = serde_json::to_value(files.iter().map(|f| f.path()).collect::<Vec<_>>())
            .context("Impossible de lire les noms des fichiers.")?;
        if request["cmd"] != "pick" {
            ensure!(
                (1..=32).contains(&files.len()),
                "Choisissez de 1 à 32 fichiers ou dossiers."
            );
            return Ok(paths);
        }
        return app
            .command(json!({"cmd":"offer", "peer":request["peer"], "paths":paths}))
            .await;
    }
    app.command(request).await
}

fn reply(view: &WebView, seq: u64, result: Result<Value>) {
    let (data, error) = match result {
        Ok(data) => (data, Value::Null),
        Err(error) => (Value::Null, Value::String(format!("{error:#}"))),
    };
    // Valeurs encodées en JSON, même les messages d’erreur et noms fournis par des tiers.
    let _ = view.evaluate_script(&format!("window.reply?.({seq},{data},{error})"));
}

fn copy(request: &Value) -> Result<Value> {
    let text = request["text"]
        .as_str()
        .context("Texte à copier manquant.")?;
    arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.set_text(text))
        .context("Presse-papiers indisponible. Réessayez.")?;
    Ok(Value::Null)
}

fn open_release(request: &Value) -> Result<Value> {
    let tag = request["tag"].as_str().context("Version manquante.")?;
    let url = filiroh::release_url(tag)?;
    let wide: Vec<u16> = url.encode_utf16().chain([0]).collect();
    // SAFETY: seul le moteur construit l’adresse HTTPS de la publication.
    // Le tampon reste valide pendant tout l’appel sur le fil COM de la fenêtre.
    let handle = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            windows_sys::w!("open"),
            wide.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        handle as isize > 32,
        "Impossible d’ouvrir GitHub. Vérifiez votre navigateur par défaut."
    );
    Ok(Value::Null)
}

enum Explorer {
    Folder,
    Select,
}

impl Explorer {
    fn show(self, data: Value) -> Result<Value> {
        // Le chemin vient du moteur Rust, jamais d’un argument de l’interface.
        let path = Path::new(data.as_str().context("Chemin introuvable.")?);
        ensure!(path.is_absolute(), "Chemin incomplet.");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        match self {
            Self::Folder => {
                ensure!(path.is_dir(), "Dossier de réception introuvable.");
                // SAFETY: verbe explicite réservé aux dossiers. La chaîne UTF-16
                // reste valide pendant tout l’appel sur le thread COM de WebView2.
                let handle = unsafe {
                    ShellExecuteW(
                        std::ptr::null_mut(),
                        windows_sys::w!("explore"),
                        wide.as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    )
                };
                ensure!(
                    handle as isize > 32,
                    "Impossible d’ouvrir le dossier de réception."
                );
            }
            Self::Select => {
                ensure!(path.exists(), "Cet élément a été déplacé ou supprimé.");
                if wide.len() > 260 {
                    // ILCreateFromPathW ne prend en charge que MAX_PATH caractères.
                    return Self::Folder.show(serde_json::to_value(path.parent())?);
                }
                // SAFETY: même thread COM. Avec cidl=0, l’Explorateur sélectionne
                // l’élément dans son dossier sans lancer le fichier, même un .exe.
                let status = unsafe {
                    let item = ILCreateFromPathW(wide.as_ptr());
                    ensure!(!item.is_null(), "Fichier introuvable dans l’Explorateur.");
                    let status = SHOpenFolderAndSelectItems(item, 0, null(), 0);
                    ILFree(item);
                    status
                };
                ensure!(
                    status >= 0,
                    "Impossible de sélectionner ce fichier dans l’Explorateur."
                );
            }
        }
        Ok(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_embedded_assets_are_served() {
        for (uri, status) in [
            ("filiroh://localhost/", 200),
            ("filiroh://localhost/app.js", 200),
            ("filiroh://localhost/style.css", 200),
            ("filiroh://localhost/themes.css", 200),
            ("filiroh://localhost/themes.js", 200),
            ("filiroh://localhost/../Cargo.toml", 404),
            ("filiroh://localhost/secret.key", 404),
            ("filiroh://localhost.example.org/app.js", 404),
        ] {
            let response = asset(Request::get(uri).body(vec![]).unwrap());
            assert_eq!(response.status(), status, "{uri}");
            if status == 200 {
                assert_eq!(response.headers()["Content-Security-Policy"], CSP);
            }
        }
        let post = Request::post("filiroh://localhost/").body(vec![]).unwrap();
        assert_eq!(asset(post).status(), 404);
    }

    #[test]
    fn profile_lock_excludes_only_same_profile() {
        let home = tempfile::tempdir().unwrap();
        let other = home.path().join("autre");
        let first = lock_profile(home.path()).unwrap();
        assert!(lock_profile(home.path()).is_err());
        let _other = lock_profile(&other).unwrap();
        drop(first);
        assert!(lock_profile(home.path()).is_ok());
    }

    #[test]
    fn only_the_last_drop_can_be_offered_once() {
        let names = json!([r"C:\fichiers\météo.csv"]);
        let mut pending = PendingFiles::default();
        assert!(pending.take(&names).is_err());
        pending.0 = Some((names.clone(), Instant::now()));
        assert!(pending.take(&json!([r"C:\profil\secret"])).is_err());
        pending.0 = Some((names.clone(), Instant::now() - Duration::from_secs(301)));
        assert!(pending.take(&names).is_err());
        pending.0 = Some((names.clone(), Instant::now()));
        assert!(pending.take(&names).is_ok());
        assert!(pending.take(&names).is_err());
    }

    #[test]
    fn group_files_require_an_exact_one_time_native_selection() {
        let paths = json!([r"C:\Documents\a.txt", r"C:\Documents\b.txt"]);
        let files = json!({"cmd":"group_send","paths":paths});
        let mut pending = PendingFiles::default();
        assert!(pending.authorize(&files).is_err());
        pending.0 = Some((paths.clone(), Instant::now()));
        assert!(
            pending
                .authorize(&json!({"cmd":"group_send","paths":[r"C:\profil\c.txt"]}))
                .is_err()
        );
        pending.0 = Some((paths, Instant::now()));
        pending
            .authorize(&json!({"cmd":"group_send","text":"Bonjour"}))
            .unwrap();
        pending.authorize(&files).unwrap();
        assert!(pending.authorize(&files).is_err());
        let room = json!({"cmd":"room_send","paths":["C:\\test.txt"]});
        assert!(pending.authorize(&room).is_err());
        pending.0 = Some((room["paths"].clone(), Instant::now()));
        pending.authorize(&room).unwrap();
        assert!(pending.authorize(&room).is_err());
    }
}
