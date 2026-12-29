use super::*;
use serde_json::{Value, json};
use std::time::Duration;
use tempfile::{TempDir, tempdir};

async fn fixture() -> Result<(TempDir, App)> {
    let dir = tempdir()?;
    let app = App::open(dir.path().into(), dir.path().join("reçus")).await?;
    app.0.db.lock().0.execute_batch(
        "
        INSERT INTO contacts(id,name,kind,ts) VALUES
          ('a','Alice','friend',1),('b','Benoît','friend',2),
          ('c','Chloé','friend',3),('x','Invitation','incoming',4),
          ('y','En attente','outgoing',5),('z','Bloqué','blocked',6);",
    )?;
    Ok((dir, app))
}
async fn save(app: &App, id: &str, name: &str, parent: &str, members: &[&str]) -> Result<String> {
    let result = app
        .command(json!({"cmd":"group_save","group":id,"name":name,
        "parent":parent,"members":members}))
        .await?;
    Ok(result.as_str().unwrap().to_owned())
}
fn send(id: &str, recursive: bool, recipients: &[&str]) -> Value {
    json!({"cmd":"group_send","group":id,"recursive":recursive,"recipients":recipients,"text":"Bonjour"})
}

#[tokio::test]
async fn rename_move_and_delete_a_branch_without_deleting_any_conversations() -> Result<()> {
    let (_dir, app) = fixture().await?;
    let work = save(&app, "", " Travail ", "", &[]).await?;
    let friends = save(&app, "", "Amis", "", &["a"]).await?;
    let site = save(&app, "", "Équipe", &work, &["b"]).await?;
    let child = save(&app, "", "Nord", &site, &["b", "c"]).await?;
    for (id, name, parent) in [
        ("", "  ", ""),
        ("", "TRAVAIL", ""),
        ("", "équipe", &work),
        ("", "Ville", "absent"),
        (&work, "Travail", &work),
        (&work, "Travail", &child),
        ("absent", "Nouveau", ""),
        ("", "a\nb", ""),
        ("", "a\u{202e}b", ""),
    ] {
        assert!(save(&app, id, name, parent, &[]).await.is_err());
    }
    assert!(save(&app, "", &"a".repeat(49), "", &[]).await.is_err());
    assert_eq!(
        site,
        save(&app, &site, "Voisins", &friends, &["a", "b", "b"]).await?
    );
    assert!(app.command(send(&work, true, &["b"])).await.is_err());
    assert_eq!(
        app.command(send(&friends, true, &["a", "b", "c", "b"]))
            .await?,
        3
    );
    assert_eq!(app.command(send(&child, false, &["b"])).await?, 1);
    let history = app.state("b", 100, &friends)?;
    assert_eq!(
        history["broadcasts"][0]["deliveries"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(history["messages"].as_array().unwrap().len(), 2);
    app.command(json!({"cmd":"group_delete","group":friends}))
        .await?;
    let v = app.state("b", 100, &child)?;
    assert_eq!(v["contacts"].as_array().unwrap().len(), 6);
    assert_eq!(v["messages"], history["messages"]);
    assert_eq!(
        v["groups"],
        json!([{"id":work,"name":"Travail","parent":null,"members":[]}])
    );
    assert_eq!(v["broadcasts"], json!([]));
    assert!(app.command(send(&child, true, &["b"])).await.is_err());
    Ok(())
}

#[tokio::test]
async fn respect_selection_and_reject_stale_or_invalid_recipients_atomically() -> Result<()> {
    let (dir, app) = fixture().await?;
    let parent = save(&app, "", "Amis", "", &["a", "b"]).await?;
    let child = save(&app, "", "Sports", &parent, &["c"]).await?;
    for peer in ["x", "y", "z", "unknown"] {
        assert!(
            save(&app, &parent, "Autre", "", &["a", peer])
                .await
                .is_err()
        );
    }
    for cmd in [
        send(&parent, true, &[]),
        send(&parent, false, &["a", "c"]),
        send(&parent, true, &["a", "z"]),
        send(&child, true, &["c", "a"]),
    ] {
        assert!(app.command(cmd).await.is_err());
    }
    save(&app, &child, "Sports", &parent, &[]).await?;
    assert!(
        app.command(send(&parent, true, &["a", "b", "c"]))
            .await
            .is_err()
    );
    let path = dir.path().join("test.txt");
    std::fs::write(&path, "Test")?;
    assert!(
        app.command(json!({"cmd":"group_send","group":parent,"recursive":true,
        "recipients":["a","b"],"paths":[path,dir.path().join("absent.txt")]}))
            .await
            .is_err()
    );
    // Simule une panne d'écriture sur le second destinataire.
    app.0.db.lock().0.execute_batch(
        "CREATE TEMP TRIGGER fail_second BEFORE INSERT ON messages
        WHEN NEW.peer='b' BEGIN SELECT RAISE(ABORT,'test'); END;",
    )?;
    assert!(
        app.command(send(&parent, false, &["a", "b"]))
            .await
            .is_err()
    );
    app.0
        .db
        .lock()
        .0
        .execute_batch("DROP TRIGGER fail_second;")?;
    assert_eq!(app.state("a", 100, &parent)?["messages"], json!([]));
    assert_eq!(app.state("a", 100, &parent)?["broadcasts"], json!([]));
    assert_eq!(app.command(send(&parent, false, &["b", "b"])).await?, 1);
    assert_eq!(app.state("a", 100, &parent)?["messages"], json!([]));
    assert_eq!(
        app.state("b", 100, &parent)?["messages"][0]["status"],
        "queued"
    );
    Ok(())
}

#[tokio::test]
async fn cancelling_one_preparation_does_not_cancel_the_other_or_retarget_after_edits() -> Result<()>
{
    let (dir, app) = fixture().await?;
    let group = save(&app, "", "Travail", "", &["a", "b"]).await?;
    let path = dir.path().join("essai.txt");
    std::fs::write(&path, b"Filiroh")?;
    let pause = app.0.hash_slots.acquire_many(2).await?;
    app.command(json!({"cmd":"group_send","group":group,"recursive":true,"recipients":["a","b"],"paths":[path]})).await?;
    let v = app.state("a", 100, &group)?;
    let id = &v["messages"][0]["id"];
    assert_eq!(v["messages"][0]["status"], "preparing");
    app.command(json!({"cmd":"cancel","peer":"a","id":id}))
        .await?;
    save(&app, &group, "Travail", "", &["c"]).await?;
    drop(pause);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !app.0.jobs.lock().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    assert_eq!(
        app.state("a", 100, &group)?["messages"][0]["status"],
        "cancelled"
    );
    let v = app.state("b", 100, &group)?;
    assert_eq!(v["messages"][0]["status"], "queued");
    assert_eq!(
        v["messages"][0]["file"]["hash"],
        blake3::hash(b"Filiroh").to_hex().as_str()
    );
    assert_eq!(app.state("c", 100, &group)?["messages"], json!([]));
    assert_eq!(
        v["broadcasts"][0]["deliveries"].as_array().unwrap().len(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn migration_preserves_existing_profile_contacts_and_pending_messages() -> Result<()> {
    let (dir, app) = fixture().await?;
    let id = app.id();
    app.command(json!({"cmd":"send","peer":"a","text":"Déjà là"}))
        .await?;
    let old = app.state("a", 100, "")?;
    // Reconstitue le schéma antérieur dans la base temporaire uniquement.
    app.0.db.lock().0.execute_batch(
        "
        DROP TRIGGER leave_groups;
        DROP TABLE group_deliveries;
        DROP TABLE group_members;
        DROP TABLE contact_groups;
    ",
    )?;
    drop(app);
    let reopened = App::open(dir.path().into(), dir.path().join("reçus")).await?;
    assert_eq!(reopened.id(), id);
    assert_eq!(reopened.state("a", 100, "")?, old);
    let group = save(&reopened, "", "Travail", "", &["a"]).await?;
    assert_eq!(reopened.command(send(&group, true, &["a"])).await?, 1);
    assert_eq!(
        reopened.state("a", 100, &group)?["messages"][0]["text"],
        "Déjà là"
    );
    Ok(())
}
