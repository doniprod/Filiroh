//! Discussions partagées sur le réseau local via l'API de l'interface.
//! Les deux invités sont amis de l'hôte mais ne sont pas amis entre eux.
use anyhow::{Result, ensure};
use filiroh::App;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;
use tokio::time::{Duration, Instant, sleep};

struct Person {
    app: App,
    id: String,
}

impl Person {
    async fn open(root: &Path, name: &str) -> Result<Self> {
        let dir = root.join(name);
        let app = App::open(dir.clone(), dir.join("reçus")).await?;
        let view = app.command(json!({"cmd":"state"})).await?;
        if view["me"]["name"] == "" {
            app.command(json!({"cmd":"profile","name":name,"internet":false}))
                .await?;
        }
        Ok(Self {
            app,
            id: view["me"]["id"].as_str().unwrap().to_owned(),
        })
    }

    async fn view(&self, room: &str) -> Result<Value> {
        self.app.command(json!({"cmd":"state","room":room})).await
    }

    async fn wait(&self, room: &str, stage: &str, ready: impl Fn(&Value) -> bool) -> Result<Value> {
        let start = Instant::now();
        loop {
            let view = self.view(room).await?;
            if ready(&view) {
                return Ok(view);
            }
            ensure!(
                start.elapsed() < Duration::from_secs(30),
                "{stage} chez {} — contacts {}, discussions {}, messages {}",
                view["me"]["name"],
                view["contacts"],
                view["rooms"],
                view["messages"]
            );
            sleep(Duration::from_millis(40)).await;
        }
    }

    async fn connect(&self, friend: &Self) -> Result<()> {
        let state = friend
            .wait("", "code local", |s| s["me"]["lan"] != "")
            .await?;
        self.app
            .command(json!({"cmd":"invite","peer":state["me"]["lan"]}))
            .await?;
        let relation = |s: &Value, id: &str, kind: &str| {
            s["contacts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == id && c["kind"] == kind && c["route"] == "direct")
        };
        let state = friend
            .wait("", "connexion", |s| {
                relation(s, &self.id, "incoming") || relation(s, &self.id, "friend")
            })
            .await?;
        if relation(&state, &self.id, "incoming") {
            friend
                .app
                .command(json!({"cmd":"accept","peer":self.id}))
                .await?;
        }
        self.wait("", "acceptation du contact", |s| {
            relation(s, &friend.id, "friend")
        })
        .await?;
        Ok(())
    }

    async fn accept(&self, room: &str) -> Result<()> {
        self.wait("", "invitation à la discussion", |s| {
            s["rooms"][0]["id"] == room && s["rooms"][0]["kind"] == "invited"
        })
        .await?;
        assert!(
            self.view(room).await?["messages"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(self.send(room, "Avant acceptation").await.is_err());
        self.app
            .command(json!({"cmd":"room_accept","room":room}))
            .await?;
        self.wait(room, "adhésion", |s| s["rooms"][0]["kind"] == "joined")
            .await?;
        Ok(())
    }

    async fn send(&self, room: &str, text: &str) -> Result<Value> {
        self.app
            .command(json!({"cmd":"room_send","room":room,"text":text}))
            .await
    }

    async fn download(&self, room: &str, id: &Value, expected: &[u8]) -> Result<()> {
        self.app
            .command(json!({"cmd":"room_download","room":room,"id":id}))
            .await?;
        self.wait(room, "téléchargement", |s| {
            s["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == *id && m["status"] == "done")
        })
        .await?;
        let path = self
            .app
            .command(json!({"cmd":"room_reveal","room":room,"id":id}))
            .await?;
        assert!(fs::read(path.as_str().unwrap())? == expected);
        Ok(())
    }

    async fn wait_direct(&self, room: &str, other: &Self, owner: &str, route: &str) -> Result<()> {
        let state = self
            .wait(room, "liaison directe entre membres", |s| {
                let members = s["rooms"][0]["members"].as_array().unwrap();
                members.len() == 3
                    && members.iter().all(|m| {
                        if m["id"] == owner {
                            m["kind"] == "owner" && m["route"] == route
                        } else {
                            m["kind"] == "joined"
                                && (m["id"] == self.id
                                    || (m["id"] == other.id && m["route"] == "direct"))
                        }
                    })
            })
            .await?;
        assert_eq!(state["contacts"].as_array().unwrap().len(), 1);
        assert_eq!(state["contacts"][0]["id"], owner);
        assert_eq!(state["contacts"][0]["route"], route);
        Ok(())
    }

    async fn offer_to(&self, room: &str, other: &Self, path: &Path) -> Result<Value> {
        let filename = path.file_name().unwrap().to_str().unwrap();
        self.app
            .command(json!({"cmd":"room_send","room":room,"paths":[path]}))
            .await?;
        let is_offer = |m: &Value| {
            m["author"] == self.id && m["file"]["name"] == filename && m["status"] == "offered"
        };
        let state = other
            .wait(room, "offre de fichier entre membres", |s| {
                s["messages"].as_array().unwrap().iter().any(is_offer)
            })
            .await?;
        Ok(state["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| is_offer(m))
            .unwrap()["id"]
            .clone())
    }
}

async fn profiles(root: &Path) -> Result<(Person, Person, Person)> {
    let a = Person::open(root, "Alice").await?;
    let b = Person::open(root, "Benoît").await?;
    let c = Person::open(root, "Chloé").await?;
    tokio::try_join!(a.connect(&b), a.connect(&c))?;
    Ok((a, b, c))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn homonymous_senders_keep_separate_folders_when_creator_relays() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let a = Person::open(root, "Camille").await?;
    let b = Person::open(root, "Second PC").await?;
    let c = Person::open(root, "Chloé").await?;
    b.app
        .command(json!({"cmd":"profile","name":"Camille","internet":false}))
        .await?;
    tokio::try_join!(a.connect(&b), a.connect(&c))?;
    let room = a
        .app
        .command(json!({"cmd":"room_create","name":"Atelier","members":[b.id,c.id]}))
        .await?;
    let r = room.as_str().unwrap();
    tokio::try_join!(b.accept(r), c.accept(r))?;
    c.wait_direct(r, &b, &a.id, "direct").await?;

    let first = root.join("Camille/plan.txt");
    let second = root.join("Second PC/plan.txt");
    fs::write(&first, b"Premier plan")?;
    fs::write(&second, b"Autre plan")?;
    let first_id = a.offer_to(r, &c, &first).await?;
    c.download(r, &first_id, b"Premier plan").await?;
    let second_id = b.offer_to(r, &c, &second).await?;
    a.wait(r, "offre disponible chez le relais", |s| {
        s["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == second_id && m["status"] == "offered")
    })
    .await?;

    // Dans le seul profil temporaire de Chloé, simuler une admission 0.3.
    // Sans accès direct aux autres invités, elle passe par la créatrice.
    let db = rusqlite::Connection::open(root.join("Chloé/filiroh.sqlite3"))?;
    assert_eq!(
        db.execute(
            "UPDATE room_members SET epoch='' WHERE room=? AND peer=?",
            [r, c.id.as_str()]
        )?,
        1
    );
    drop(db);
    assert_eq!(c.view(r).await?["rooms"][0]["mesh"], false);
    c.download(r, &second_id, b"Autre plan").await?;
    let inbox = root.join("Chloé/reçus");
    assert_eq!(fs::read(inbox.join("Camille/plan.txt"))?, b"Premier plan");
    assert_eq!(fs::read(inbox.join("Camille (2)/plan.txt"))?, b"Autre plan");
    tokio::join!(a.app.shutdown(), b.app.shutdown(), c.app.shutdown());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn common_thread_and_member_file_with_creator_online() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let (a, b, c) = profiles(root).await?;
    let room = a
        .app
        .command(json!({"cmd":"room_create","name":"Week-end","members":[b.id,c.id]}))
        .await?;
    let r = room.as_str().unwrap();
    a.send(r, "Départ samedi ?").await?;
    tokio::try_join!(b.accept(r), c.accept(r))?;
    b.wait(r, "message d'accueil", |s| {
        s["messages"][0]["text"] == "Départ samedi ?"
    })
    .await?;
    b.send(r, "Oui !").await?;
    c.wait(r, "réponse de Benoît", |s| {
        s["messages"][1]["text"] == "Oui !"
    })
    .await?;
    c.send(r, "À 9 h ?").await?;

    let mut ids = Vec::new();
    for who in [&a, &b, &c] {
        let state = who
            .wait(r, "fil commun", |s| {
                s["messages"][2]["text"] == "À 9 h ?" && s["messages"][2]["status"] != "queued"
            })
            .await?;
        let info = &state["rooms"][0];
        assert_eq!(info["owner"], a.id);
        assert_eq!(info["members"].as_array().unwrap().len(), 3);
        assert_eq!(info["unread"], 2);
        let posts = state["messages"].as_array().unwrap();
        assert_eq!(posts.len(), 3);
        for (i, (author, name, text)) in [
            (&a, "Alice", "Départ samedi ?"),
            (&b, "Benoît", "Oui !"),
            (&c, "Chloé", "À 9 h ?"),
        ]
        .into_iter()
        .enumerate()
        {
            let msg = &posts[i];
            assert_eq!(msg["author"], author.id);
            assert_eq!(msg["name"], name);
            assert_eq!(msg["mine"], who.id == author.id);
            assert_eq!(msg["text"], text);
            if ids.len() == i {
                ids.push(msg["id"].clone());
            }
            assert_eq!(msg["id"], ids[i]);
        }
    }
    b.app.command(json!({"cmd":"room_read","room":r})).await?;
    assert_eq!(b.view(r).await?["rooms"][0]["unread"], 0);
    assert_eq!(c.view(r).await?["rooms"][0]["unread"], 2);

    // Chloé télécharge en premier. Le créateur n'a pas besoin d'accepter
    // le fichier et pourra ensuite le télécharger pour lui-même.
    let source = root.join("Tracé été.bin");
    let content: Vec<_> = (0..1024 * 1024 + 57).map(|i| (i % 251) as u8).collect();
    fs::write(&source, &content)?;
    b.app
        .command(json!({"cmd":"room_send","room":r,"paths":[source]}))
        .await?;
    let state = c
        .wait(r, "offre partagée", |s| {
            s["messages"][3]["status"] == "offered"
        })
        .await?;
    let file = &state["messages"][3];
    assert_eq!(file["author"], b.id);
    assert_eq!(file["file"]["name"], "Tracé été.bin");
    assert!(file.get("path").is_none());
    assert!(!root.join("Chloé/reçus/Benoît/Tracé été.bin").exists());
    c.download(r, &file["id"], &content).await?;
    // Chloé a pour seul contact Alice, la créatrice qui peut relayer le
    // transfert. Le dossier doit porter le nom de Benoît, auteur du fichier.
    assert!(root.join("Chloé/reçus/Benoît/Tracé été.bin").is_file());
    assert!(!root.join("Chloé/reçus/Alice/Tracé été.bin").exists());
    assert!(!root.join("Alice/reçus/Benoît/Tracé été.bin").exists());
    a.wait(r, "offre chez le créateur", |s| {
        s["messages"][3]["status"] == "offered"
    })
    .await?;
    a.download(r, &file["id"], &content).await?;
    assert!(root.join("Alice/reçus/Benoît/Tracé été.bin").is_file());

    // Une annulation de l'auteur parvient aux deux autres participants.
    b.app
        .command(json!({"cmd":"room_send","room":r,"paths":[source]}))
        .await?;
    let state = c
        .wait(r, "seconde offre", |s| {
            s["messages"][4]["status"] == "offered"
        })
        .await?;
    let second = &state["messages"][4]["id"];
    b.app
        .command(json!({"cmd":"room_cancel","room":r,"id":second}))
        .await?;
    for who in [&a, &c] {
        who.wait(r, "retrait de l'offre", |s| {
            s["messages"][4]["status"] == "cancelled"
        })
        .await?;
        assert!(
            who.app
                .command(json!({"cmd":"room_download","room":r,"id":second}))
                .await
                .is_err()
        );
    }

    // La discussion ne crée ni nouvelles amitiés ni messages privés.
    for who in [&b, &c] {
        let private = who.app.command(json!({"cmd":"state","peer":a.id})).await?;
        assert_eq!(private["contacts"].as_array().unwrap().len(), 1);
        assert_eq!(private["contacts"][0]["unread"], 0);
        assert_eq!(private["messages"], json!([]));
        assert_eq!(who.view(r).await?["messages"].as_array().unwrap().len(), 5);
    }
    tokio::join!(a.app.shutdown(), b.app.shutdown(), c.app.shutdown());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invitation_boundary_host_restart_and_removal() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let (a, b, c) = profiles(root).await?;
    let room = a
        .app
        .command(json!({"cmd":"room_create","name":"Chantier","members":[b.id]}))
        .await?;
    let r = room.as_str().unwrap();
    b.accept(r).await?;
    a.send(r, "Avant l'invitation de Chloé").await?;
    b.wait(r, "échange initial", |s| {
        s["messages"][0]["author"] == a.id
    })
    .await?;
    assert!(
        b.app
            .command(json!({"cmd":"room_edit","room":r,"name":"Intrus","members":[]}))
            .await
            .is_err()
    );
    assert!(c.send(r, "Sans invitation").await.is_err());
    a.app
        .command(json!({"cmd":"room_edit","room":r,"name":"Chantier nord","members":[b.id,c.id]}))
        .await?;
    c.accept(r).await?;
    c.send(r, "Bonjour").await?;
    b.wait(r, "nouveau membre", |s| {
        s["messages"][1]["author"] == c.id && s["rooms"][0]["name"] == "Chantier nord"
    })
    .await?;

    // Le créateur retrouve son identité et le message envoyé pendant son absence.
    // Chloé peut déjà avoir reçu le message de Benoît à ce stade.
    a.app.shutdown().await;
    drop(a);
    b.wait(r, "hôte hors ligne", |s| {
        s["contacts"][0]["route"] == "offline"
    })
    .await?;
    b.send(r, "En attente").await?;
    assert!(matches!(
        b.view(r).await?["messages"][2]["status"].as_str(),
        Some("queued" | "sent")
    ));
    let a = Person::open(root, "Alice").await?;
    tokio::try_join!(b.connect(&a), c.connect(&a))?;
    let state = c
        .wait(r, "livraison après reconnexion", |s| {
            s["messages"][1]["text"] == "En attente"
        })
        .await?;
    assert_eq!(state["messages"][0]["text"], "Bonjour");
    assert_eq!(state["messages"].as_array().unwrap().len(), 2);
    let restored = a
        .wait(r, "rattrapage du créateur", |s| {
            s["messages"][2]["text"] == "En attente"
        })
        .await?;
    assert_eq!(restored["messages"].as_array().unwrap().len(), 3);

    // Chloé connaît l'identifiant d'une offre existante. Il ne suffit plus
    // pour obtenir le fichier après son retrait, même en passant par l'API.
    let plan = root.join("plan.txt");
    fs::write(&plan, b"Nord")?;
    a.app
        .command(json!({"cmd":"room_send","room":r,"paths":[plan]}))
        .await?;
    let state = c
        .wait(r, "offre de l'hôte", |s| {
            s["messages"][2]["status"] == "offered"
        })
        .await?;
    let file = &state["messages"][2]["id"];
    a.app
        .command(json!({"cmd":"room_edit","room":r,"name":"Chantier nord","members":[b.id]}))
        .await?;
    c.wait(r, "retrait de Chloé", |s| {
        s["rooms"][0]["kind"] == "closed"
    })
    .await?;
    assert!(c.send(r, "Après le retrait").await.is_err());
    assert!(
        c.app
            .command(json!({"cmd":"room_download","room":r,"id":file}))
            .await
            .is_err()
    );
    a.send(r, "Réservé aux membres restants").await?;
    b.wait(r, "dernière livraison", |s| {
        s["messages"][4]["text"] == "Réservé aux membres restants"
    })
    .await?;
    b.download(r, file, b"Nord").await?;
    assert!(!root.join("Chloé/reçus/Alice/plan.txt").exists());
    assert_eq!(c.view(r).await?["messages"].as_array().unwrap().len(), 3);
    a.app.command(json!({"cmd":"room_leave","room":r})).await?;
    b.wait(r, "fermeture", |s| s["rooms"][0]["kind"] == "closed")
        .await?;
    assert!(b.send(r, "Après fermeture").await.is_err());
    b.app.command(json!({"cmd":"room_delete","room":r})).await?;
    let state = b.view("").await?;
    assert_eq!(state["rooms"], json!([]));
    assert_eq!(state["contacts"][0]["kind"], "friend");
    tokio::join!(a.app.shutdown(), b.app.shutdown(), c.app.shutdown());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn members_exchange_and_restart_without_creator_then_converge() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let (a, b, c) = profiles(root).await?;
    let alice = a.id.clone();
    let room = a
        .app
        .command(json!({"cmd":"room_create","name":"Randonnée","members":[b.id,c.id]}))
        .await?;
    let r = room.as_str().unwrap();
    tokio::try_join!(b.accept(r), c.accept(r))?;
    tokio::try_join!(
        b.wait_direct(r, &c, &alice, "direct"),
        c.wait_direct(r, &b, &alice, "direct")
    )?;

    // Même une offre reçue avant la coupure doit pouvoir être téléchargée
    // depuis son auteur une fois le créateur complètement arrêté.
    let trace = root.join("Tracé.txt");
    fs::write(&trace, b"Sentier bleu")?;
    let before = b.offer_to(r, &c, &trace).await?;
    a.wait(r, "offre initiale chez le créateur", |s| {
        s["messages"][0]["id"] == before
    })
    .await?;
    a.app.shutdown().await;
    drop(a);
    tokio::try_join!(
        b.wait_direct(r, &c, &alice, "offline"),
        c.wait_direct(r, &b, &alice, "offline")
    )?;
    c.download(r, &before, b"Sentier bleu").await?;

    b.send(r, "On prend quelle carte ?").await?;
    c.wait(r, "question directe", |s| {
        s["messages"][1]["text"] == "On prend quelle carte ?" && s["messages"][1]["author"] == b.id
    })
    .await?;
    c.send(r, "Je vous la partage.").await?;
    b.wait(r, "réponse directe", |s| {
        s["messages"][2]["text"] == "Je vous la partage." && s["messages"][2]["author"] == c.id
    })
    .await?;
    let map = root.join("Carte du lac.bin");
    let content: Vec<_> = (0..1_048_593).map(|i| (i % 223) as u8).collect();
    fs::write(&map, &content)?;
    let shared = c.offer_to(r, &b, &map).await?;
    b.download(r, &shared, &content).await?;

    let old = root.join("Ancienne carte.txt");
    fs::write(&old, b"Obsolete")?;
    let revoked = c.offer_to(r, &b, &old).await?;
    c.app
        .command(json!({"cmd":"room_cancel","room":r,"id":revoked}))
        .await?;
    b.wait(r, "révocation directe", |s| {
        s["messages"][4]["status"] == "cancelled"
    })
    .await?;
    assert!(
        b.app
            .command(json!({"cmd":"room_download","room":r,"id":revoked}))
            .await
            .is_err()
    );

    // Seul Benoît reste en ligne. Chloé doit recevoir son message dès son
    // retour sans échange de codes privés et sans redémarrage du créateur.
    let chloe = c.id.clone();
    c.app.shutdown().await;
    drop(c);
    b.wait(r, "deux membres hors ligne", |s| {
        s["rooms"][0]["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == chloe && m["route"] == "offline")
    })
    .await?;
    b.send(r, "Je prends la boussole.").await?;
    let c = Person::open(root, "Chloé").await?;
    assert_eq!(chloe, c.id);
    tokio::try_join!(
        b.wait_direct(r, &c, &alice, "offline"),
        c.wait_direct(r, &b, &alice, "offline")
    )?;
    c.wait(r, "reprise sans créateur", |s| {
        s["messages"][5]["text"] == "Je prends la boussole."
    })
    .await?;
    c.send(r, "À demain !").await?;
    let synced = b
        .wait(r, "réponse après redémarrage", |s| {
            s["messages"][6]["text"] == "À demain !"
        })
        .await?;
    let signature = |s: &Value| {
        s["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| json!([m["id"], m["author"], m["text"], m["file"]]))
            .collect::<Vec<_>>()
    };
    let expected = signature(&synced);
    assert_eq!(expected.len(), 7);
    assert_eq!(signature(&c.view(r).await?), expected);

    // Les deux membres peuvent faire parvenir leurs offres et réponses au
    // créateur dans un ordre réseau différent. Le fil final doit être unique.
    let a = Person::open(root, "Alice").await?;
    assert_eq!(a.id, alice);
    tokio::try_join!(b.connect(&a), c.connect(&a))?;
    let restored = a
        .wait(r, "rattrapage des échanges", |s| {
            s["messages"].as_array().unwrap().len() >= 7
                && s["messages"][4]["status"] == "cancelled"
        })
        .await?;
    assert_eq!(signature(&restored), expected);
    assert!(
        a.app
            .command(json!({"cmd":"room_download","room":r,"id":revoked}))
            .await
            .is_err()
    );
    a.download(r, &shared, &content).await?;
    a.send(r, "Merci pour la carte.").await?;
    let final_thread = signature(&a.view(r).await?);
    assert_eq!(final_thread.len(), 8);
    for member in [&b, &c] {
        let state = member
            .wait(r, "fil réunifié", |s| {
                s["messages"][7]["text"] == "Merci pour la carte."
            })
            .await?;
        assert_eq!(signature(&state), final_thread);
        let private = member
            .app
            .command(json!({"cmd":"state","peer":alice}))
            .await?;
        assert_eq!(private["contacts"].as_array().unwrap().len(), 1);
        assert_eq!(private["contacts"][0]["id"], alice);
        assert_eq!(private["messages"], json!([]));
    }
    tokio::join!(a.app.shutdown(), b.app.shutdown(), c.app.shutdown());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn migrate_03_then_sync_from_a_member_while_author_is_offline() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let (a, b, c) = profiles(root).await?;
    let (alice, ben, chloe) = (a.id.clone(), b.id.clone(), c.id.clone());
    let room = a
        .app
        .command(json!({"cmd":"room_create","name":"Atelier","members":[ben,chloe]}))
        .await?;
    let r = room.as_str().unwrap();
    tokio::try_join!(b.accept(r), c.accept(r))?;
    tokio::try_join!(
        b.wait_direct(r, &c, &alice, "direct"),
        c.wait_direct(r, &b, &alice, "direct")
    )?;
    a.send(r, "Projet initial").await?;
    let first = a.view(r).await?["messages"][0]["id"].clone();
    for member in [&b, &c] {
        member
            .wait(r, "historique initial", |s| s["messages"][0]["id"] == first)
            .await?;
    }
    tokio::join!(a.app.shutdown(), b.app.shutdown(), c.app.shutdown());
    drop((a, b, c));

    // Reconstituer uniquement les trois bases temporaires au format 0.3.
    // Le créateur connaissait alors les admissions de tous les membres.
    // Chaque invité conservait sa propre admission dans rooms.epoch.
    for name in ["Alice", "Benoît", "Chloé"] {
        let db = rusqlite::Connection::open(root.join(name).join("filiroh.sqlite3"))?;
        db.execute_batch(
            "
            DROP TABLE mesh_queue;
            DROP TABLE IF EXISTS mesh_invitations;
            DROP TABLE mesh_posts;
            DROP INDEX IF EXISTS room_timeline;
            DELETE FROM room_queue;
        ",
        )?;
        if name != "Alice" {
            assert_eq!(
                db.execute("UPDATE room_members SET epoch='',since=0 WHERE room=?", [r])?,
                3
            );
        }
    }

    let b = Person::open(root, "Benoît").await?;
    let c = Person::open(root, "Chloé").await?;
    assert_eq!(b.id, ben);
    assert_eq!(c.id, chloe);
    for member in [&b, &c] {
        let s = member.view(r).await?;
        assert_eq!(s["rooms"][0]["mesh"], false);
        assert_eq!(s["messages"][0]["id"], first);
    }
    let a = Person::open(root, "Alice").await?;
    assert_eq!(a.id, alice);
    tokio::try_join!(a.connect(&b), a.connect(&c))?;
    tokio::try_join!(
        b.wait_direct(r, &c, &alice, "direct"),
        c.wait_direct(r, &b, &alice, "direct")
    )?;
    for member in [&a, &b, &c] {
        assert_eq!(member.view(r).await?["rooms"][0]["mesh"], true);
    }

    a.app.shutdown().await;
    drop(a);
    tokio::try_join!(
        b.wait_direct(r, &c, &alice, "offline"),
        c.wait_direct(r, &b, &alice, "offline")
    )?;
    let text = "Le plan sera prêt vendredi.";
    b.send(r, text).await?;
    let copy = c
        .wait(r, "copie chez Chloé", |s| s["messages"][1]["text"] == text)
        .await?;
    assert_eq!(copy["messages"][1]["author"], ben);
    b.app.shutdown().await;
    drop(b);
    c.wait(r, "auteur absent", |s| {
        s["rooms"][0]["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == ben && m["route"] == "offline")
    })
    .await?;

    // Alice et Benoît n'ont jamais été en ligne ensemble depuis la publication.
    // Seule la copie de Chloé peut restituer ce texte au créateur.
    let a = Person::open(root, "Alice").await?;
    a.connect(&c).await?;
    let state = a
        .wait(r, "rattrapage depuis Chloé seule", |s| {
            s["messages"][1]["text"] == text
        })
        .await?;
    assert_eq!(state["messages"].as_array().unwrap().len(), 2);
    assert_eq!(state["messages"][0]["id"], first);
    let recovered = &state["messages"][1];
    assert_eq!(recovered["id"], copy["messages"][1]["id"]);
    assert_eq!(recovered["author"], ben);
    assert_eq!(recovered["name"], "Benoît");
    assert_eq!(recovered["mine"], false);
    assert!(
        state["contacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == ben && p["route"] == "offline")
    );
    tokio::join!(a.app.shutdown(), c.app.shutdown());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn send_directory_to_room_and_private_list_then_restart_author() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let (a, b, c) = profiles(root).await?;
    let source = root.join("Été");
    fs::create_dir_all(source.join("Images/Vide"))?;
    fs::write(source.join("Images/été.txt"), "Une balade")?;
    let room = a
        .app
        .command(json!({"cmd":"room_create","name":"Week-end","members":[b.id,c.id]}))
        .await?;
    let r = room.as_str().unwrap();
    tokio::try_join!(b.accept(r), c.accept(r))?;
    b.wait_direct(r, &c, &a.id, "direct").await?;
    let shared = root.join("Vacances");
    let private = root.join("Réception Alice");
    fs::create_dir(&shared)?;
    fs::create_dir(&private)?;
    b.app.set_download_folder("", r, Some(shared.clone()))?;
    b.app
        .set_download_folder(&a.id, "", Some(private.clone()))?;
    let list = a
        .app
        .command(json!({"cmd":"group_save","group":"","name":"Amis","members":[b.id,c.id]}))
        .await?;
    let sent=a.app.command(json!({"cmd":"group_send","group":list,"recursive":true,"recipients":[b.id,c.id],"paths":[source]})).await?;
    assert_eq!(sent, 2);
    // Chaque participant reçoit la même offre privée, indépendante du salon.
    let mut ids = Vec::new();
    for person in [&b, &c] {
        let start = Instant::now();
        loop {
            let v = person
                .app
                .command(json!({"cmd":"state","peer":a.id}))
                .await?;
            if v["messages"][0]["status"] == "offered" {
                assert_eq!(v["messages"][0]["file"]["name"], "Été");
                ids.push(v["messages"][0]["id"].clone());
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(30),
                "Diffusion du dossier"
            );
            sleep(Duration::from_millis(40)).await;
        }
    }
    a.app.shutdown().await;
    drop(a);
    c.app
        .command(json!({"cmd":"room_send","room":r,"paths":[source]}))
        .await?;
    let state = b
        .wait(r, "dossier partagé sans le créateur", |s| {
            s["messages"][0]["status"] == "offered"
        })
        .await?;
    let id = state["messages"][0]["id"].clone();
    assert_eq!(state["messages"][0]["file"]["name"], "Été");
    b.app
        .command(json!({"cmd":"room_download","room":r,"id":id}))
        .await?;
    b.wait(r, "réception dans le dossier du salon", |s| {
        s["messages"][0]["status"] == "done"
    })
    .await?;
    let shared_album = shared.join("Chloé").join("Été");
    let private_album = private.join("Alice").join("Été");
    assert!(shared_album.is_dir());
    assert_eq!(
        b.app
            .command(json!({"cmd":"room_reveal","room":r,"id":id}))
            .await?,
        json!(shared_album)
    );
    assert!(!root.join("Alice/Envois").exists() && !root.join("Chloé/Envois").exists());
    assert!(
        state["messages"][0]["file"]["hash"]
            .as_str()
            .unwrap()
            .starts_with("tree1:")
    );
    assert!(!private_album.exists());
    let a = Person::open(root, "Alice").await?;
    a.connect(&b).await?;
    b.app
        .command(json!({"cmd":"download","peer":a.id,"id":ids[0]}))
        .await?;
    let start = Instant::now();
    loop {
        if b.app.command(json!({"cmd":"state","peer":a.id})).await?["messages"][0]["status"]
            == "done"
        {
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(25),
            "Réception privée après redémarrage"
        );
        sleep(Duration::from_millis(50)).await;
    }
    for path in [&private_album, &shared_album] {
        assert!(path.join("Images/Vide").is_dir());
        assert_eq!(
            fs::read_to_string(path.join("Images/été.txt"))?,
            "Une balade"
        );
    }
    assert_eq!(
        b.app
            .command(json!({"cmd":"reveal","peer":a.id,"id":ids[0]}))
            .await?,
        json!(private_album)
    );
    tokio::join!(a.app.shutdown(), b.app.shutdown(), c.app.shutdown());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn profile_photo_for_friends_and_members_with_creator_offline() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let a = Person::open(root, "Alice").await?;
    let b = Person::open(root, "Benoît").await?;
    let c = Person::open(root, "Chloé").await?;
    let image = root.join("portrait.png");
    let set_photo = |photo: String| {
        b.app.command(json!({
            "cmd":"profile","name":"Benoît","internet":false,"photo":photo
        }))
    };
    image::RgbImage::from_pixel(220, 180, image::Rgb([20, 120, 211])).save(&image)?;
    set_photo(App::prepare_photo(&image)?).await?;
    let blue = b.view("").await?["photos"][&b.id]
        .as_str()
        .unwrap()
        .to_owned();

    // Une demande en attente ne donne pas accès à la photo de son auteur.
    let state = a.wait("", "code local", |s| s["me"]["lan"] != "").await?;
    b.app
        .command(json!({"cmd":"invite","peer":state["me"]["lan"]}))
        .await?;
    let pending = a
        .wait("", "demande", |s| s["contacts"][0]["kind"] == "incoming")
        .await?;
    assert!(pending["photos"][&b.id].is_null());
    assert!(a.app.photo_jpeg(&blue)?.is_none());
    a.app.command(json!({"cmd":"accept","peer":b.id})).await?;
    a.wait("", "photo de l'ami", |s| s["photos"][&b.id] == blue)
        .await?;
    assert_eq!(a.app.photo_jpeg(&blue)?, b.app.photo_jpeg(&blue)?);
    a.connect(&c).await?;
    let room = a
        .app
        .command(json!({"cmd":"room_create","name":"Photos","members":[b.id,c.id]}))
        .await?;
    let r = room.as_str().unwrap();
    b.accept(r).await?;
    let invited = c
        .wait("", "invitation", |s| s["rooms"][0]["kind"] == "invited")
        .await?;
    assert!(invited["photos"][&b.id].is_null());
    c.accept(r).await?;
    c.wait_direct(r, &b, &a.id, "direct").await?;
    c.wait(r, "première photo du membre", |s| {
        s["photos"][&b.id] == blue
    })
    .await?;

    let owner = a.id.clone();
    a.app.shutdown().await;
    drop(a);
    c.wait_direct(r, &b, &owner, "offline").await?;
    image::RgbImage::from_pixel(210, 220, image::Rgb([231, 82, 20])).save(&image)?;
    set_photo(App::prepare_photo(&image)?).await?;
    let orange = b.view("").await?["photos"][&b.id]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(orange, blue);
    c.wait(r, "photo modifiée sans le créateur", |s| {
        s["photos"][&b.id] == orange
    })
    .await?;
    assert_eq!(c.app.photo_jpeg(&orange)?, b.app.photo_jpeg(&orange)?);
    assert!(c.app.photo_jpeg(&blue)?.is_none());

    // Le retrait doit aussi effacer une ancienne vignette après reconnexion.
    c.app.shutdown().await;
    drop(c);
    set_photo(String::new()).await?;
    let c = Person::open(root, "Chloé").await?;
    c.wait_direct(r, &b, &owner, "offline").await?;
    c.wait(r, "retrait après reconnexion", |s| {
        s["photos"][&b.id].is_null()
    })
    .await?;
    assert!(c.app.photo_jpeg(&orange)?.is_none());
    tokio::join!(b.app.shutdown(), c.app.shutdown());
    Ok(())
}
