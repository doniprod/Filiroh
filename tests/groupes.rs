//! Parcours de diffusion utilisant uniquement les commandes publiques de Filiroh.
use anyhow::{Result, ensure};
use filiroh::App;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;
use tokio::time::{Duration, Instant, sleep};

async fn state(app: &App, peer: &str, group: &str) -> Result<Value> {
    app.command(json!({"cmd":"state", "peer":peer, "group":group}))
        .await
}

async fn wait(
    app: &App,
    peer: &str,
    group: &str,
    stage: &str,
    ready: impl Fn(&Value) -> bool,
) -> Result<Value> {
    let start = Instant::now();
    loop {
        let view = state(app, peer, group).await?;
        if ready(&view) {
            return Ok(view);
        }
        ensure!(
            start.elapsed() < Duration::from_secs(30),
            "{stage} — contacts {}, messages {}, envois {}",
            view["contacts"],
            view["messages"],
            view["broadcasts"]
        );
        sleep(Duration::from_millis(40)).await;
    }
}

async fn profile(root: &Path, name: &str) -> Result<(App, String)> {
    let dir = root.join(name);
    let app = App::open(dir.clone(), dir.join("reçus")).await?;
    app.command(json!({"cmd":"profile", "name":name, "internet":false}))
        .await?;
    let view = state(&app, "", "").await?;
    Ok((app, view["me"]["id"].as_str().unwrap().to_owned()))
}

async fn connect(sender: &App, from: &str, friend: &App, to: &str) -> Result<()> {
    let v = wait(friend, "", "", "code Wi-Fi", |v| v["me"]["lan"] != "").await?;
    sender
        .command(json!({"cmd":"invite", "peer":v["me"]["lan"]}))
        .await?;
    wait(friend, from, "", "invitation", |v| {
        v["contacts"][0]["kind"] == "incoming"
    })
    .await?;
    friend.command(json!({"cmd":"accept", "peer":from})).await?;
    wait(sender, to, "", "confirmation", |v| {
        v["contacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == to && c["kind"] == "friend" && c["route"] == "direct")
    })
    .await?;
    Ok(())
}

async fn create(app: &App, name: &str, parent: Option<&str>, member: &str) -> Result<String> {
    let id = app
        .command(json!({
            "cmd":"group_save", "group":"", "name":name, "parent":parent, "members":[member]
        }))
        .await?;
    Ok(id.as_str().unwrap().to_owned())
}

fn file<'a>(items: &'a Value, name: &str) -> &'a Value {
    items
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["file"]["name"] == name)
        .unwrap()
}

const SHARED: &str = "Plan d’étage.bin";
const OPTIONAL: &str = "Notes.txt";

async fn receive(app: &App, from: &str, private: &str, other: &str, accept: bool) -> Result<()> {
    // L'ordre des offres dépend du temps de calcul de chaque empreinte.
    let view = wait(app, from, "", "offres groupées", |v| {
        v["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["status"] == "offered")
            .count()
            == 2
    })
    .await?;
    let messages = &view["messages"];
    assert_eq!(messages.as_array().unwrap().len(), 4);
    assert_eq!(messages[0]["text"], private);
    assert_eq!(messages[1]["text"], "Pour tous");
    // Un tiers peut être découvert sur le LAN, mais ne figure ni dans les
    // messages individuels ni dans la liste des contacts du destinataire.
    assert_eq!(view["groups"], json!([]));
    assert_eq!(view["broadcasts"], json!([]));
    assert_eq!(view["contacts"].as_array().unwrap().len(), 1);
    let payload = messages.to_string();
    for secret in [other, "Travail", "Chantier", "Équipe A"] {
        assert!(!payload.contains(secret));
    }
    let optional = if accept { "download" } else { "decline" };
    for (name, cmd) in [(SHARED, "download"), (OPTIONAL, optional)] {
        app.command(json!({"cmd":cmd, "peer":from, "id":file(messages,name)["id"]}))
            .await?;
    }
    Ok(())
}

fn delivered(broadcast: &Value, id: &str, status: &str) -> bool {
    let items = broadcast["deliveries"].as_array().unwrap();
    items.len() == 2
        && items
            .iter()
            .any(|row| row["peer"] == id && row["status"] == status)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nested_groups_send_once_per_friend_and_track_independent_receipts() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let (a, alice) = profile(root, "Alice").await?;
    let (b, ben) = profile(root, "Benoît").await?;
    let (c, chloe) = profile(root, "Chloé").await?;
    tokio::try_join!(
        connect(&a, &alice, &b, &ben),
        connect(&a, &alice, &c, &chloe)
    )?;

    // Benoît appartient à deux niveaux. Chloé n'est joignable qu'en descendant
    // deux fois depuis le groupe principal.
    let work = create(&a, "Travail", None, &ben).await?;
    let site = create(&a, "Chantier", Some(&work), &ben).await?;
    let team = create(&a, "Équipe A", Some(&site), &chloe).await?;
    for (group, recursive, recipients, text) in [
        (&work, false, vec![&ben], "Membres directs"),
        (&team, true, vec![&chloe], "Sous-groupe seul"),
        (&work, true, vec![&ben, &chloe], "Pour tous"),
    ] {
        let count = a
            .command(json!({
                "cmd":"group_send", "group":group, "recursive":recursive,
                "recipients":recipients, "text":text
            }))
            .await?;
        assert_eq!(count, json!(recipients.len()));
    }

    let bytes = vec![127u8; 1024 * 1024 + 19];
    fs::write(root.join(SHARED), &bytes)?;
    fs::write(root.join(OPTIONAL), b"Notes")?;
    let count = a
        .command(json!({
            "cmd":"group_send", "group":work, "recursive":true, "recipients":[ben,chloe],
            "paths":[root.join(SHARED),root.join(OPTIONAL)]
        }))
        .await?;
    assert_eq!(count, 2);
    tokio::try_join!(
        receive(&b, &alice, "Membres directs", &chloe, false),
        receive(&c, &alice, "Sous-groupe seul", &ben, true)
    )?;
    let view = wait(&a, "", &work, "accusés individuels", |v| {
        let history = &v["broadcasts"];
        if history.as_array().unwrap().len() != 4 {
            return false;
        }
        let shared = file(history, SHARED);
        let optional = file(history, OPTIONAL);
        delivered(shared, &ben, "done")
            && delivered(shared, &chloe, "done")
            && delivered(optional, &ben, "declined")
            && delivered(optional, &chloe, "done")
    })
    .await?;
    for name in ["Benoît", "Chloé"] {
        let dir = root.join(name).join("reçus").join("Alice");
        assert!(fs::read(dir.join(SHARED))? == bytes);
        if name == "Benoît" {
            assert!(!dir.join(OPTIONAL).exists());
        } else {
            assert_eq!(fs::read(dir.join(OPTIONAL))?, b"Notes");
        }
    }

    tokio::join!(a.shutdown(), b.shutdown(), c.shutdown());
    drop((a, b, c));
    let dir = root.join("Alice");
    let a = App::open(dir.clone(), dir.join("reçus")).await?;
    let saved = state(&a, "", &work).await?;
    assert_eq!(saved["me"]["id"], alice);
    assert_eq!(saved["groups"].as_array().unwrap().len(), 3);
    for (id, parent, member) in [
        (&work, None, &ben),
        (&site, Some(&work), &ben),
        (&team, Some(&site), &chloe),
    ] {
        let group = saved["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["id"] == id.as_str())
            .unwrap();
        assert_eq!(group["parent"], json!(parent));
        assert_eq!(group["members"], json!([member]));
    }
    assert_eq!(saved["broadcasts"].as_array().unwrap().len(), 4);
    assert_eq!(
        file(&saved["broadcasts"], SHARED)["id"],
        file(&view["broadcasts"], SHARED)["id"]
    );
    assert!(delivered(
        file(&saved["broadcasts"], OPTIONAL),
        &ben,
        "declined"
    ));
    a.command(json!({"cmd":"block", "peer":ben})).await?;
    a.command(json!({"cmd":"remove", "peer":chloe})).await?;
    let end = state(&a, &ben, &work).await?;
    assert!(
        end["groups"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["members"] == json!([]))
    );
    assert_eq!(end["messages"].as_array().unwrap().len(), 4);
    assert_eq!(state(&a, &chloe, "").await?["messages"], json!([]));
    a.shutdown().await;
    Ok(())
}
