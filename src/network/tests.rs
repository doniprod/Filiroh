use super::*;
use crate::{files::Meta, uid};
use serde_json::{Value, json};
use std::path::Path;
use tempfile::tempdir;

async fn open(dir: &Path) -> App {
    App::open(dir.to_owned(), dir.join("reçus")).await.unwrap()
}
async fn profile(dir: &Path, name: &str) -> App {
    let a = open(dir).await;
    a.command(json!({"cmd":"profile","name":name,"internet":false}))
        .await
        .unwrap();
    a
}
async fn wait(a: &App, b: &App, stage: &str, f: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let v = a.state(&b.id(), 100, "").unwrap();
        if f(&v) {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(40), "{stage} : {v}");
        sleep(Duration::from_millis(45)).await;
    }
}
async fn link(a: &App, b: &App, code: &str) {
    a.command(json!({"cmd":"invite","peer":code}))
        .await
        .unwrap();
    wait(b, a, "requête", |v| v["contacts"][0]["kind"] == "incoming").await;
    assert!(
        a.command(json!({"cmd":"send","peer":b.id(),"text":"test"}))
            .await
            .is_err()
    );
    assert!(b.delivery(&a.id(), &uid(), "test", None).is_err());
    b.command(json!({"cmd":"accept","peer":a.id()}))
        .await
        .unwrap();
    wait(a, b, "confirmation", |v| {
        v["contacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == b.id() && c["kind"] == "friend")
    })
    .await;
}
async fn exchange(a: &App, b: &App, dir: &Path, len: usize) {
    a.command(json!({"cmd":"send","peer":b.id(),"text":"Été 🛶\n<test>"}))
        .await
        .unwrap();
    let v = wait(b, a, "message", |v| {
        v["messages"][0]["text"] == "Été 🛶\n<test>"
    })
    .await;
    assert_eq!(v["contacts"][0]["unread"], 1);
    let id = v["messages"][0]["id"].as_str().unwrap();
    b.delivery(&a.id(), id, "Été 🛶\n<test>", None).unwrap();
    assert!(b.delivery(&a.id(), id, "different", None).is_err());
    assert_eq!(
        b.state(&a.id(), 100, "").unwrap()["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    b.command(json!({"cmd":"read","peer":a.id()}))
        .await
        .unwrap();
    assert_eq!(
        b.state(&a.id(), 100, "").unwrap()["contacts"][0]["unread"],
        0
    );
    let f = dir.join("Pièce d’essai – 1.bin");
    let bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
    std::fs::write(&f, &bytes).unwrap();
    b.command(json!({"cmd":"offer","peer":a.id(),"paths":[f]}))
        .await
        .unwrap();
    let v = wait(a, b, "offre", |v| v["messages"][1]["status"] == "offered").await;
    let id = &v["messages"][1]["id"];
    assert!(!a.0.downloads.exists());
    a.command(json!({"cmd":"download","peer":b.id(),"id":id}))
        .await
        .unwrap();
    wait(a, b, "réception", |v| v["messages"][1]["status"] == "done").await;
    wait(b, a, "accusé", |v| v["messages"][1]["status"] == "done").await;
    let path = a
        .command(json!({"cmd":"reveal","peer":b.id(),"id":id}))
        .await
        .unwrap();
    let sender = v["contacts"][0]["name"].as_str().unwrap();
    assert_eq!(
        path,
        json!(a.0.downloads.join(sender).join(f.file_name().unwrap()))
    );
    assert_eq!(std::fs::read(path.as_str().unwrap()).unwrap(), bytes);
    assert!(
        a.command(json!({"cmd":"download","peer":b.id(),"id":id}))
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lan_chat_file_restart_and_block() {
    let root = tempdir().unwrap();
    let a = profile(&root.path().join("A"), "Alice").await;
    let b = profile(&root.path().join("B"), "Benoît").await;
    let v = wait(&b, &a, "adresse locale", |v| v["me"]["lan"] != "").await;
    assert_eq!(v["me"]["relay"], false);
    assert!(a.invite(&a.id()).is_err());
    assert!(a.invite(&format!("{}@8.8.8.8:443", b.id())).is_err());
    link(&a, &b, v["me"]["lan"].as_str().unwrap()).await;
    exchange(&a, &b, root.path(), 4 * 1024 * 1024 + 53).await;
    let bi = b.id();
    let ai = a.id();
    b.shutdown().await;
    drop(b);
    wait(&a, &a, "déconnexion", |v| {
        v["contacts"][0]["route"] == "offline"
    })
    .await;
    a.command(json!({"cmd":"send","peer":bi,"text":"Hors ligne"}))
        .await
        .unwrap();
    assert_eq!(
        a.state(&bi, 100, "").unwrap()["messages"][2]["status"],
        "queued"
    );
    a.shutdown().await;
    drop(a);
    let b = open(&root.path().join("B")).await;
    let a = open(&root.path().join("A")).await;
    assert_eq!((ai, bi), (a.id(), b.id()));
    let v = wait(&b, &a, "adresse locale", |v| v["me"]["lan"] != "").await;
    a.invite(v["me"]["lan"].as_str().unwrap()).unwrap();
    wait(&b, &a, "livraison après redémarrage", |v| {
        v["messages"][2]["text"] == "Hors ligne"
    })
    .await;
    let bad = Meta {
        name: "../ailleurs.txt".into(),
        size: 3,
        hash: "c".repeat(64),
    };
    assert!(b.delivery(&a.id(), &uid(), "", Some(&bad)).is_err());
    b.command(json!({"cmd":"block","peer":a.id()}))
        .await
        .unwrap();
    assert!(b.delivery(&a.id(), &uid(), "test", None).is_err());
    assert!(b.invite(&a.id()).is_err());
    b.command(json!({"cmd":"remove","peer":a.id()}))
        .await
        .unwrap();
    assert_eq!(b.state(&a.id(), 100, "").unwrap()["messages"], json!([]));
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requiert une interface acceptant la multidiffusion"]
async fn discovery() {
    let root = tempdir().unwrap();
    let a = profile(&root.path().join("A"), "A").await;
    let b = profile(&root.path().join("B"), "B").await;
    wait(&a, &b, "découverte mDNS", |v| {
        v["nearby"].as_array().unwrap().contains(&json!(b.id()))
    })
    .await;
    link(&a, &b, &b.id()).await;
    assert_eq!(
        a.state(&b.id(), 10, "").unwrap()["contacts"][0]["route"],
        "direct"
    );
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "connexion au réseau public Iroh, uniquement des données de test"]
async fn public_relay_only() {
    async fn relay(dir: &Path, name: &str) -> App {
        let app = open(dir).await;
        app.0
            .db
            .lock()
            .0
            .execute("UPDATE profile SET internet=1,name=?", [name])
            .unwrap();
        let net = Network::build(app.0.key.clone(), true, true).await.unwrap();
        app.0.network.lock().replace(net.clone());
        net.run(app.clone());
        timeout(Duration::from_secs(25), net.0.ep.online())
            .await
            .unwrap_or_else(|_| panic!("Statut relais : {:?}", net.0.ep.home_relay_status().get()));
        assert_eq!(net.0.ep.addr().ip_addrs().count(), 0);
        app
    }
    let root = tempdir().unwrap();
    let a = relay(&root.path().join("A"), "Test A").await;
    let b = relay(&root.path().join("B"), "Test B").await;
    let c = relay(&root.path().join("C"), "Test C").await;
    sleep(Duration::from_secs(3)).await;
    link(&a, &b, &b.id()).await;
    exchange(&a, &b, root.path(), 64 * 1024 + 23).await;
    assert_eq!(
        a.state(&b.id(), 10, "").unwrap()["contacts"][0]["route"],
        "relay"
    );
    link(&a, &c, &c.id()).await;
    let members = [b.id(), c.id()];
    let group = a
        .command(json!({
            "cmd":"group_save", "name":"Test", "members":members
        }))
        .await
        .unwrap();
    let file = root.path().join("Diffusion.bin");
    let content = vec![19u8; 32771];
    std::fs::write(&file, &content).unwrap();
    a.command(json!({
        "cmd":"group_send", "group":group, "recursive":true,
        "recipients":members, "paths":[file]
    }))
    .await
    .unwrap();
    for friend in [&b, &c] {
        let v = wait(friend, &a, "offre groupée via relais", |v| {
            v["messages"]
                .as_array()
                .unwrap()
                .last()
                .is_some_and(|m| m["status"] == "offered")
        })
        .await;
        assert_eq!(v["contacts"][0]["route"], "relay");
        let last = v["messages"].as_array().unwrap().last().unwrap();
        friend
            .command(json!({"cmd":"download","peer":a.id(),"id":last["id"]}))
            .await
            .unwrap();
    }
    for friend in [&b, &c] {
        wait(&a, friend, "livraison groupée via relais", |v| {
            v["messages"]
                .as_array()
                .unwrap()
                .last()
                .is_some_and(|m| m["status"] == "done")
        })
        .await;
        assert_eq!(
            std::fs::read(friend.0.downloads.join("Test A/Diffusion.bin")).unwrap(),
            content
        );
    }
    let state = a.state("", 100, group.as_str().unwrap()).unwrap();
    let deliveries = state["broadcasts"][0]["deliveries"].as_array().unwrap();
    assert_eq!(deliveries.len(), 2);
    assert!(deliveries.iter().all(|d| d["status"] == "done"));
    discussion_over_relay(&a, &b, &c, root.path()).await;
    b.shutdown().await;
    c.shutdown().await;
}

async fn discussion_over_relay(a: &App, b: &App, c: &App, dir: &Path) {
    async fn until(app: &App, room: &Value, check: impl Fn(&Value) -> bool) -> Value {
        timeout(Duration::from_secs(40), async {
            loop {
                let state = app
                    .command(json!({"cmd":"state","room":room}))
                    .await
                    .unwrap();
                if check(&state) {
                    break state;
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("Discussion sur relais")
    }
    let room = a
        .command(json!({"cmd":"room_create","name":"Discussion de test","members":[b.id(),c.id()]}))
        .await
        .unwrap();
    for member in [b, c] {
        until(member, &room, |v| v["rooms"][0]["kind"] == "invited").await;
        member
            .command(json!({"cmd":"room_accept","room":room}))
            .await
            .unwrap();
    }
    // Aucun transport IP ou mDNS dans ce test. Attendre la confirmation
    // de la composition puis éteindre complètement le créateur.
    for (app, other) in [(b, c), (c, b)] {
        until(app, &room, |v| {
            v["rooms"][0]["mesh"] == true
                && v["rooms"][0]["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m["id"] == other.id() && m["route"] == "relay")
        })
        .await;
    }
    a.shutdown().await;
    for app in [b, c] {
        until(app, &room, |v| v["contacts"][0]["route"] == "offline").await;
    }
    c.command(json!({"cmd":"room_send","room":room,"text":"Bonjour au groupe"}))
        .await
        .unwrap();
    let view = until(b, &room, |v| {
        v["messages"][0]["text"] == "Bonjour au groupe"
    })
    .await;
    assert_eq!(view["messages"][0]["author"], c.id());
    let data = vec![42u8; 32_817];
    let path = dir.join("Discussion.bin");
    std::fs::write(&path, &data).unwrap();
    b.command(json!({"cmd":"room_send","room":room,"paths":[path]}))
        .await
        .unwrap();
    let view = until(c, &room, |v| v["messages"][1]["status"] == "offered").await;
    assert_eq!(view["messages"][1]["author"], b.id());
    c.command(json!({"cmd":"room_download","room":room,"id":view["messages"][1]["id"]}))
        .await
        .unwrap();
    until(c, &room, |v| v["messages"][1]["status"] == "done").await;
    let author = c.0.downloads.join("Test B");
    assert_eq!(std::fs::read(author.join("Discussion.bin")).unwrap(), data);
    assert!(!a.0.downloads.join("Test B/Discussion.bin").exists());
    let album = dir.join("Album");
    std::fs::create_dir_all(album.join("Été/Vide")).unwrap();
    std::fs::write(album.join("Été/vue.bin"), &data).unwrap();
    b.command(json!({"cmd":"room_send","room":room,"paths":[album]}))
        .await
        .unwrap();
    let v = until(c, &room, |v| v["messages"][2]["status"] == "offered").await;
    c.command(json!({"cmd":"room_download","room":room,"id":v["messages"][2]["id"]}))
        .await
        .unwrap();
    until(c, &room, |v| v["messages"][2]["status"] == "done").await;
    assert_eq!(
        std::fs::read(author.join("Album/Été/vue.bin")).unwrap(),
        data
    );
    assert!(author.join("Album/Été/Vide").is_dir());
    assert!(!a.0.downloads.join("Test B/Album").exists());
    for (member, other) in [(b, c), (c, b)] {
        assert_eq!(
            member.state(&a.id(), 10, "").unwrap()["contacts"][0]["route"],
            "offline"
        );
        assert_eq!(
            member
                .0
                .network
                .lock()
                .as_ref()
                .unwrap()
                .mesh_route(&other.id()),
            "relay"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_resume_chat_and_revocation() {
    let root = tempdir().unwrap();
    let a = profile(&root.path().join("A"), "A").await;
    let b = profile(&root.path().join("B"), "B").await;
    let v = wait(&b, &a, "adresse locale", |v| v["me"]["lan"] != "").await;
    let lan = v["me"]["lan"].as_str().unwrap();
    link(&a, &b, lan).await;
    let big = root.path().join("Classeur.bin");
    let original = root.path().join("Projet");
    std::fs::create_dir(&original).unwrap();
    b.set_download_folder(&a.id(), "", Some(original.clone()))
        .unwrap();
    let original = original.join("A");
    let bytes = vec![173u8; 32 * 1024 * 1024 + 53];
    std::fs::write(&big, &bytes).unwrap();
    a.command(json!({"cmd":"offer","peer":b.id(),"paths":[big]}))
        .await
        .unwrap();
    let v = wait(&b, &a, "offre", |v| v["messages"][0]["status"] == "offered").await;
    let id = &v["messages"][0]["id"];
    b.command(json!({"cmd":"download","peer":a.id(),"id":id}))
        .await
        .unwrap();
    // Observe real network bytes on disk, then interrupt the stream in the same way as Pause.
    let m =
        b.0.db
            .lock()
            .message(&a.id(), id.as_str().unwrap())
            .unwrap();
    timeout(Duration::from_secs(8), async {
        while crate::files::partial_size(&original, &m.token) == 0 {
            sleep(Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
    b.command(json!({"cmd":"cancel","peer":a.id(),"id":id}))
        .await
        .unwrap();
    let v = wait(&b, &a, "pause", |v| v["messages"][0]["status"] == "paused").await;
    assert!(v["messages"][0]["progress"].as_u64().unwrap() > 0);
    b.set_download_folder(&a.id(), "", None).unwrap();
    assert_eq!(b.download_folder(&a.id(), "").unwrap(), b.0.downloads);
    assert!(!b.0.downloads.join("A/Classeur.bin").exists());
    a.command(json!({"cmd":"send","peer":b.id(),"text":"Toujours là ?"}))
        .await
        .unwrap();
    wait(&b, &a, "chat indépendant", |v| {
        v["messages"][1]["text"] == "Toujours là ?"
    })
    .await;
    timeout(Duration::from_secs(8), async {
        while !a.0.jobs.lock().is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    b.command(json!({"cmd":"download","peer":a.id(),"id":id}))
        .await
        .unwrap();
    wait(&a, &b, "reprise", |v| v["messages"][0]["status"] == "done").await;
    assert_eq!(std::fs::read(original.join("Classeur.bin")).unwrap(), bytes);
    let tiny = root.path().join("texte.txt");
    std::fs::write(&tiny, b"test").unwrap();
    a.command(json!({"cmd":"offer","peer":b.id(),"paths":[tiny,tiny]}))
        .await
        .unwrap();
    let v = wait(&b, &a, "lot", |v| v["messages"][3]["status"] == "offered").await;
    b.command(json!({"cmd":"decline","peer":a.id(),"id":v["messages"][2]["id"]}))
        .await
        .unwrap();
    a.command(json!({"cmd":"cancel","peer":b.id(),"id":v["messages"][3]["id"]}))
        .await
        .unwrap();
    wait(&a, &b, "refus", |v| {
        v["messages"][2]["status"] == "declined"
    })
    .await;
    wait(&b, &a, "annulation", |v| {
        v["messages"][3]["status"] == "cancelled"
    })
    .await;
    let conn =
        b.0.network
            .lock()
            .as_ref()
            .unwrap()
            .connection(&a.id())
            .unwrap();
    let (reply, _, _) = wire::call(
        &conn,
        Request::Fetch {
            id: v["messages"][3]["id"].as_str().unwrap().into(),
        },
    )
    .await
    .unwrap();
    assert!(matches!(reply, Reply::Denied));
    let (reply, _) = wire::fetch(
        &conn,
        Request::Fetch {
            id: v["messages"][3]["id"].as_str().unwrap().into(),
        },
        2,
    )
    .await
    .unwrap();
    assert!(matches!(reply, Reply::Denied));
    assert!(!b.0.downloads.join("A/texte.txt").exists());
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn private_folder_resumes_inside_a_file_after_restart_and_cleans_up() -> Result<()> {
    use crate::files::partial_size;
    use std::{
        fs,
        io::{self, Read},
    };

    const LARGE: u64 = 64 * 1024 * 1024 + 53;
    const CHECKPOINT: u64 = 4 * 1024 * 1024;
    async fn pause(
        sender: &App,
        receiver: &App,
        source: &Path,
        target: &Path,
        index: usize,
    ) -> Result<(String, String, u64)> {
        let peer = sender.id();
        sender
            .command(json!({"cmd":"offer","peer":receiver.id(),"paths":[source]}))
            .await?;
        let view = wait(receiver, sender, "offre du dossier", |v| {
            v["messages"][index]["status"] == "offered"
        })
        .await;
        let id = view["messages"][index]["id"].as_str().unwrap().to_owned();
        let message = receiver.0.db.lock().message(&peer, &id)?;
        let meta = message.file.unwrap();
        assert!(meta.is_tree() && meta.size > LARGE);
        let token = message.token;
        receiver
            .command(json!({"cmd":"download","peer":peer,"id":id}))
            .await?;
        timeout(Duration::from_secs(20), async {
            while partial_size(target, &token) < CHECKPOINT {
                assert!(
                    receiver.0.jobs.lock().contains_key(&token),
                    "Réception terminée avant la pause"
                );
                sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .context("Aucun point de reprise du dossier")?;
        receiver
            .command(json!({"cmd":"cancel","peer":peer,"id":id}))
            .await?;
        let paused = wait(receiver, sender, "pause du dossier", |v| {
            v["messages"][index]["status"] == "paused"
                && !receiver.0.jobs.lock().contains_key(&token)
        })
        .await;
        let saved = paused["messages"][index]["progress"].as_u64().unwrap();
        // Même en comptant l'index et tous les autres fichiers avant le
        // grand fichier, l'interruption tombe à l'intérieur de celui-ci.
        assert!(saved > meta.size - LARGE && (CHECKPOINT..LARGE).contains(&saved));
        assert!((saved..LARGE).contains(&partial_size(target, &token)));
        Ok((id, token, saved))
    }

    let root = tempdir()?;
    let dir = root.path();
    let source = dir.join("Voyage");
    let original = dir.join("Première destination");
    let next = dir.join("Nouvelle destination");
    fs::create_dir(&original)?;
    fs::create_dir(&next)?;
    fs::create_dir_all(source.join("Images/Vide"))?;
    fs::write(source.join("Avant.txt"), b"debut")?;
    fs::write(source.join("Suite.txt"), b"fin")?;
    fs::write(source.join("Images/vide.bin"), [])?;
    let big = source.join("Images/Été.bin");
    // Motif déterministe non périodique pour détecter les décalages de reprise.
    let mut data = blake3::Hasher::new().finalize_xof().take(LARGE);
    assert_eq!(io::copy(&mut data, &mut fs::File::create(&big)?)?, LARGE);
    let digest = |file| -> io::Result<_> {
        Ok(blake3::Hasher::new()
            .update_reader(fs::File::open(file)?)?
            .finalize())
    };
    let expected = digest(big)?;
    let a = profile(&dir.join("A"), "Alice").await;
    let b = profile(&dir.join("B"), "Benoît").await;
    let v = wait(&b, &a, "adresse locale", |v| v["me"]["lan"] != "").await;
    link(&a, &b, v["me"]["lan"].as_str().unwrap()).await;
    b.set_download_folder("", "", Some(original.clone()))?;
    let original = original.join("Alice");
    let (id, token, saved) = pause(&a, &b, &source, &original, 0).await?;
    b.set_download_folder("", "", Some(next.clone()))?;
    let recipient = b.id();
    b.shutdown().await;
    wait(&a, &b, "déconnexion du destinataire", |v| {
        v["contacts"][0]["route"] == "offline" && a.0.jobs.lock().is_empty()
    })
    .await;
    drop(b);

    let b = open(&dir.join("B")).await;
    assert_eq!(b.id(), recipient);
    assert_eq!(b.download_folder(&a.id(), "")?, next);
    let restored = partial_size(&original, &token);
    assert!((saved..LARGE).contains(&restored));
    let v = wait(&b, &a, "nouvelle adresse locale", |v| v["me"]["lan"] != "").await;
    assert_eq!(v["messages"][0]["status"], "paused");
    assert_eq!(v["messages"][0]["progress"], restored);
    a.invite(v["me"]["lan"].as_str().unwrap())?;
    wait(&b, &a, "reconnexion", |v| {
        v["contacts"][0]["route"] == "direct"
    })
    .await;
    // L'expéditeur peut accepter la demande, mais aucun octet du dossier
    // ne peut encore partir. La jauge doit déjà compter les données locales.
    let slots = &a.0.upload_slots;
    let permits = slots.acquire_many(slots.available_permits() as u32).await?;
    b.command(json!({"cmd":"download","peer":a.id(),"id":id}))
        .await?;
    let before = wait(&b, &a, "position avant la reprise du réseau", |v| {
        let m = &v["messages"][0];
        m["status"] == "transferring" && m["progress"].as_u64().is_some_and(|n| n >= saved)
    })
    .await;
    assert!(before["messages"][0]["progress"].as_u64().unwrap() < LARGE);
    drop(permits);
    wait(&a, &b, "dossier repris et reçu", |v| {
        v["messages"][0]["status"] == "done"
    })
    .await;
    let received = original.join("Voyage");
    assert_eq!(
        b.command(json!({"cmd":"reveal","peer":a.id(),"id":id}))
            .await?,
        json!(received)
    );
    assert_eq!(fs::read(received.join("Avant.txt"))?, b"debut");
    assert_eq!(digest(received.join("Images/Été.bin"))?, expected);
    assert_eq!(fs::read(received.join("Suite.txt"))?, b"fin");
    assert!(fs::read(received.join("Images/vide.bin"))?.is_empty());
    assert_eq!(fs::read_dir(received.join("Images/Vide"))?.count(), 0);
    assert_eq!(fs::read_dir(received.join("Images"))?.count(), 3);
    assert_eq!(fs::read_dir(&received)?.count(), 3);
    assert_eq!(fs::read_dir(&original)?.count(), 1);
    assert_eq!(fs::read_dir(&next)?.count(), 0);
    assert_eq!(partial_size(&original, &token), 0);

    // Une nouvelle offre suit le nouveau réglage. Un refus après la pause
    // doit supprimer tous les fichiers temporaires de cette réception.
    let next = next.join("Alice");
    let (second, token, _) = pause(&a, &b, &source, &next, 1).await?;
    b.command(json!({"cmd":"decline","peer":a.id(),"id":second}))
        .await?;
    wait(&a, &b, "refus du dossier", |v| {
        v["messages"][1]["status"] == "declined"
    })
    .await;
    timeout(Duration::from_secs(8), async {
        while next.try_exists()? && fs::read_dir(&next)?.next().is_some() {
            sleep(Duration::from_millis(20)).await;
        }
        io::Result::Ok(())
    })
    .await
    .context("Restes après refus d’un dossier")??;
    assert_eq!(partial_size(&next, &token), 0);
    assert_eq!(digest(received.join("Images/Été.bin"))?, expected);
    tokio::join!(a.shutdown(), b.shutdown());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn withdraw_never_erases_history() {
    let root = tempdir().unwrap();
    let a = profile(&root.path().join("A"), "A").await;
    let b = profile(&root.path().join("B"), "B").await;
    let v = wait(&b, &a, "adresse locale", |v| v["me"]["lan"] != "").await;
    let lan = v["me"]["lan"].as_str().unwrap();
    a.invite(lan).unwrap();
    wait(&b, &a, "demande", |v| {
        v["contacts"][0]["kind"] == "incoming"
    })
    .await;
    wait(&a, &b, "connexion", |v| {
        v["contacts"][0]["route"] == "direct"
    })
    .await;
    b.command(json!({"cmd":"remove","peer":a.id()}))
        .await
        .unwrap();
    wait(&a, &b, "retrait", |v| v["contacts"] == json!([])).await;
    link(&a, &b, lan).await;
    a.command(json!({"cmd":"send","peer":b.id(),"text":"Historique"}))
        .await
        .unwrap();
    wait(&b, &a, "message", |v| {
        v["messages"][0]["text"] == "Historique"
    })
    .await;
    let conn =
        a.0.network
            .lock()
            .as_ref()
            .unwrap()
            .connection(&b.id())
            .unwrap();
    wire::call(&conn, Request::Withdraw).await.unwrap();
    let v = b.state(&a.id(), 100, "").unwrap();
    assert_eq!(v["contacts"][0]["kind"], "friend");
    assert_eq!(v["messages"][0]["text"], "Historique");
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "utilise les réglages Internet réels et la découverte locale"]
async fn switch_modes_while_connected() {
    let root = tempdir().unwrap();
    let a = profile(&root.path().join("A"), "A").await;
    let b = profile(&root.path().join("B"), "B").await;
    let v = wait(&b, &a, "adresse locale", |v| v["me"]["lan"] != "").await;
    link(&a, &b, v["me"]["lan"].as_str().unwrap()).await;
    for internet in [true, false] {
        let txt = if internet { "En ligne" } else { "Local" };
        for p in [&a, &b] {
            p.command(json!({"cmd":"profile","name":txt,"internet":internet}))
                .await
                .unwrap();
            let state = p.state("", 1, "").unwrap();
            assert_eq!(state["me"]["internet"], internet);
            if !internet {
                assert_eq!(state["me"]["relay"], false);
            }
        }
        if internet {
            wait(&a, &b, "connexion au réseau public", |v| {
                v["me"]["relay"] == true
            })
            .await;
        }
        a.command(json!({"cmd":"send","peer":b.id(),"text":txt}))
            .await
            .unwrap();
        wait(&b, &a, "changement de mode", |v| {
            v["contacts"][0]["preview"] == txt && v["contacts"][0]["name"] == txt
        })
        .await;
    }
    a.shutdown().await;
    b.shutdown().await;
}

#[test]
fn same_subnet_uses_wifi_and_new_interfaces_wait_for_active_transfers() {
    let cellular = (IpAddr::from([10, 0, 2, 15]), 24);
    let wifi = (IpAddr::from([10, 0, 2, 16]), 24);
    let ethernet = (IpAddr::from([192, 168, 2, 15]), 24);
    let mut available = vec![cellular, wifi, ethernet];
    prioritize_wifi(&mut available, &[wifi]);
    assert_eq!(available, [wifi, ethernet]);
    assert!(!changed_interfaces(&[wifi], &available, true));
    assert!(changed_interfaces(&[wifi], &available, false));
    assert!(changed_interfaces(&[wifi], &[ethernet], true));
    assert!(changed_interfaces(&[wifi], &[(wifi.0, 28)], true));
    let mut fallback = vec![cellular, ethernet];
    prioritize_wifi(&mut fallback, &[]);
    assert_eq!(fallback, [cellular, ethernet]);
}
