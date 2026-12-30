//! Moitié Windows d'InteropTest. Lancer `cargo run --release --example interop_android`
//! puis passer le contenu de target/interop-code.txt à l'instrumentation via -e peer.
//! Pour les pièces jointes de groupe, ajouter `-- --public` côté Windows
//! et `-e public yes -e groupFiles yes` côté Android.
use anyhow::{Context, Result, ensure};
use filiroh::App;
use serde_json::{Value, json};
use std::{fs, io::Write, net::SocketAddr, path::Path};
use tokio::time::{Duration, Instant, sleep};

const FILE_LEN: usize = 524_325;
const NESTED_LEN: usize = 262_157;

// Même série déterministe que dans InteropTest.java, avec une graine par source.
fn bytes(len: usize, seed: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i * 31 + i / 257 + seed) % 251) as u8)
        .collect()
}

async fn wait(
    app: &App,
    peer: &str,
    room: &str,
    stage: &str,
    ready: impl Fn(&Value) -> bool,
) -> Result<Value> {
    println!("Attente — {stage}");
    let deadline = Instant::now()
        + Duration::from_secs(if peer.is_empty() && room.is_empty() {
            240
        } else {
            90
        });
    loop {
        let view = app
            .command(json!({"cmd":"state","peer":peer,"room":room}))
            .await?;
        for m in view["messages"].as_array().context("Historique absent")? {
            ensure!(
                !matches!(
                    m["status"].as_str(),
                    Some("failed" | "paused" | "cancelled" | "declined")
                ),
                "{stage} — {m}"
            );
        }
        if ready(&view) {
            return Ok(view);
        }
        ensure!(
            Instant::now() < deadline,
            "{stage} — délai dépassé, contacts {}, messages {}, relais {}",
            view["contacts"],
            view["messages"],
            view["me"]["relay"]
        );
        sleep(Duration::from_millis(150)).await;
    }
}

async fn invitation(app: &App) -> Result<(String, String)> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let view = app.command(json!({"cmd":"state"})).await?;
        let me = &view["me"];
        let id = me["id"].as_str().context("ID Windows absent")?;
        let lan = me["lan"].as_str().unwrap_or_default();
        if let Some((_, addresses)) = lan.split_once('@') {
            let candidates: Vec<_> = addresses
                .split(',')
                .filter_map(|s| s.parse::<SocketAddr>().ok())
                .filter(SocketAddr::is_ipv4)
                .take(5)
                .collect();
            if let Some(first) = candidates.first() {
                // L'émulateur joint la boucle locale du PC via 10.0.2.2.
                // Les autres adresses permettent aussi le test sur un téléphone.
                let mut code = format!("{id}@10.0.2.2:{}", first.port());
                for addr in candidates {
                    code.push_str(&format!(",{addr}"));
                }
                return Ok((id.into(), code));
            }
        }
        if Instant::now() >= deadline {
            println!("Aucune IPv4 privée, utilisation de l'ID Iroh seul.");
            return Ok((id.into(), id.into()));
        }
        sleep(Duration::from_millis(100)).await;
    }
}

async fn connect(app: &App) -> Result<String> {
    let (id, code) = invitation(app).await?;
    let android = format!("Android-{}", &id[..12]);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    fs::create_dir_all(&dir)?;
    let path = dir.join("interop-code.txt");
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(code.as_bytes())?;
    tmp.persist(&path)?;
    println!("Code prêt dans {}", path.display());
    let matches = |c: &Value| c["kind"] == "incoming" && c["name"] == android;
    let result = wait(app, "", "", "invitation Android", |v| {
        v["contacts"].as_array().unwrap().iter().any(matches)
    })
    .await;
    if fs::read_to_string(&path).as_deref().ok() == Some(code.as_str()) {
        fs::remove_file(&path)?;
    }
    let view = result?;
    let contact = view["contacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| matches(c))
        .unwrap();
    let peer = contact["id"].as_str().context("ID Android absent")?;
    app.command(json!({"cmd":"accept", "peer":peer})).await?;
    Ok(peer.to_owned())
}

fn verify(dir: &Path, prefix: &str, seed: usize) -> Result<()> {
    ensure!(
        fs::read(dir.join(format!("{prefix}Android.bin")))? == bytes(FILE_LEN, seed),
        "Fichier Android différent"
    );
    let tree = dir.join(format!("Dossier {prefix}Android"));
    ensure!(
        fs::read(tree.join("Été/vue 01.bin"))? == bytes(NESTED_LEN, seed + 1),
        "Fichier imbriqué Android différent"
    );
    ensure!(
        fs::read(tree.join("zéro.txt"))?.is_empty()
            && fs::read_dir(tree.join("vide"))?.next().is_none()
            && fs::read_dir(tree.join("Été"))?.count() == 1
            && fs::read_dir(tree)?.count() == 3,
        "Arborescence Android différente"
    );
    Ok(())
}

async fn transfer(app: &App, root: &Path, peer: &str, room: &str) -> Result<Value> {
    let direct = room.is_empty();
    let (prefix, offset) = if direct { ("", 0) } else { ("Groupe ", 11) };
    let view = wait(app, peer, room, "deux offres Android", |v| {
        let messages = v["messages"].as_array().unwrap();
        (!direct
            || messages
                .iter()
                .any(|m| m["mine"] == false && m["text"] == "Bonjour d’Android 👋"))
            && messages
                .iter()
                .filter(|m| m["mine"] == false && m["status"] == "offered")
                .count()
                == 2
    })
    .await?;
    let file = root.join(format!("{prefix}Windows.bin"));
    let tree = root.join(format!("Dossier {prefix}Windows"));
    fs::write(&file, bytes(FILE_LEN, 21 + offset))?;
    fs::create_dir_all(tree.join("Été"))?;
    fs::create_dir(tree.join("vide"))?;
    fs::write(tree.join("zéro.txt"), [])?;
    fs::write(tree.join("Été/vue 01.bin"), bytes(NESTED_LEN, 22 + offset))?;
    if direct {
        app.command(json!({"cmd":"send", "peer":peer, "text":"Bonjour de Windows 👋"}))
            .await?;
        app.command(json!({"cmd":"offer", "peer":peer, "paths":[file,tree]}))
            .await?;
    } else {
        app.command(json!({"cmd":"room_send", "room":room, "paths":[file,tree]}))
            .await?;
    }
    for name in [
        format!("{prefix}Android.bin"),
        format!("Dossier {prefix}Android"),
    ] {
        let offer = view["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["mine"] == false && m["status"] == "offered" && m["file"]["name"] == name)
            .with_context(|| format!("Offre absente — {name}"))?;
        ensure!(
            offer["file"]["size"]
                .as_u64()
                .is_some_and(|n| n <= 1_048_576),
            "Offre de test trop volumineuse"
        );
        let cmd = if direct { "download" } else { "room_download" };
        app.command(json!({"cmd":cmd, "peer":peer, "room":room, "id":offer["id"]}))
            .await?;
    }
    let done = wait(app, peer, room, "deux réceptions Android", |v| {
        let messages = v["messages"].as_array().unwrap();
        let count = |mine: bool| {
            messages
                .iter()
                .filter(|m| m["mine"] == mine && m["status"] == "done")
                .count()
        };
        // En groupe, une offre reste active pour les autres lecteurs.
        count(false) == 2 && (!direct || count(true) == 2)
    })
    .await?;
    let id = done["me"]["id"].as_str().context("ID Windows absent")?;
    let sender = format!("Android-{}", &id[..12]);
    ensure!(
        done["contacts"][0]["name"] == sender,
        "Nom du contact Android inattendu"
    );
    verify(&root.join("Recus").join(sender), prefix, 71 + offset)?;
    Ok(done)
}

async fn exchange(app: &App, root: &Path) -> Result<()> {
    app.command(json!({"cmd":"profile", "name":"Windows (test)", "internet":true}))
        .await?;
    let peer = connect(app).await?;
    let done = transfer(app, root, &peer, "").await?;
    let contact = done["contacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == peer)
        .unwrap();
    println!(
        "Réception Windows vérifiée, route Iroh {}",
        contact["route"]
    );
    let room = app
        .command(json!({"cmd":"room_create","name":"Essai Android","members":[peer]}))
        .await?;
    let room = room.as_str().context("Discussion absente")?;
    wait(
        app,
        "",
        room,
        "réponse Android dans la discussion",
        |view| {
            view["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["mine"] == false && m["text"] == "Discussion depuis Android")
        },
    )
    .await?;
    app.command(json!({"cmd":"room_send","room":room,"text":"Discussion depuis Windows"}))
        .await?;
    if std::env::args().skip(1).any(|arg| arg == "--public") {
        transfer(app, root, "", room).await?;
        println!("Fichier et dossier Android vérifiés dans la discussion.");
    }
    app.command(json!({"cmd":"send", "peer":peer, "text":"Windows OK"}))
        .await?;
    wait(
        app,
        &peer,
        "",
        "vérification des octets sur Android",
        |v| {
            let messages = v["messages"].as_array().unwrap();
            messages
                .iter()
                .any(|m| m["mine"] == false && m["text"] == "Android OK")
                && messages.iter().any(|m| {
                    m["mine"] == true && m["text"] == "Windows OK" && m["status"] == "sent"
                })
        },
    )
    .await?;
    // Laisser parvenir le dernier accusé avant de fermer l'endpoint.
    sleep(Duration::from_millis(500)).await;
    println!("INTEROP OK — messages, fichiers et arborescences vérifiés dans les deux sens.");
    Ok(())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 3)]
async fn run(root: &Path) -> Result<()> {
    let app = App::open(root.join("Profil"), root.join("Recus")).await?;
    let result = exchange(&app, root).await;
    app.shutdown().await;
    result
}

fn main() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    run(tmp.path())
}
