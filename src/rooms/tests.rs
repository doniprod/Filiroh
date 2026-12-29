use super::*;
use iroh::SecretKey;
use tempfile::{TempDir, tempdir};

fn identity() -> String {
    SecretKey::generate().public().to_string()
}
async fn host() -> Result<(TempDir, App, String, String)> {
    let dir = tempdir()?;
    let a = App::open(dir.path().into(), dir.path().join("download")).await?;
    let (b, c) = (identity(), identity());
    {
        let db = a.0.db.lock();
        db.0.execute("UPDATE profile SET name='Alex'", [])?;
        db.0.execute("INSERT INTO contacts(id,name,kind,ts) VALUES(?,'Camille','friend',0),(?,'Lou','friend',0)",[&b,&c])?;
    }
    Ok((dir, a, b, c))
}
fn packet(r: &str, epoch: &str, event: Event) -> Envelope {
    Envelope {
        room: r.to_owned(),
        epoch: epoch.to_owned(),
        event,
    }
}
fn epoch(app: &App, room: &str, peer: &str) -> Result<String> {
    Ok(app.0.db.lock().0.query_row(
        "SELECT epoch FROM room_members WHERE room=? AND peer=?",
        [room, peer],
        |r| r.get(0),
    )?)
}
fn submit(id: &str, text: &str) -> Event {
    Event::Submit {
        id: id.to_owned(),
        text: text.to_owned(),
        file: None,
    }
}

#[tokio::test]
async fn invite_does_not_disclose_other_invitees_and_replays_are_harmless() -> Result<()> {
    let (_dir, a, b, c) = host().await?;
    let room = a
        .command(json!({"cmd":"room_create","name":"Week-end","members":[b,c,b]}))
        .await?;
    let r = room.as_str().unwrap();
    let (n, invitation) = a.next_room(&b)?.unwrap();
    let epoch = invitation.epoch.clone();
    let Event::Roster { members, .. } = invitation.event else {
        panic!()
    };
    assert_eq!(members.len(), 2);
    assert!(!members.iter().any(|m| m.id == c));
    a.room_ack(n, true)?;
    let id = uid();
    let msg = packet(r, &epoch, submit(&id, "Test"));
    assert!(a.receive_room(&b, msg.clone()).is_err());
    assert!(a.receive_room(&c, packet(r, &epoch, Event::Join)).is_err());
    let join = packet(r, &epoch, Event::Join);
    a.receive_room(&b, join.clone())?;
    a.receive_room(&b, join)?;
    a.receive_room(&b, msg.clone())?;
    a.receive_room(&b, msg.clone())?;
    assert!(
        a.receive_room(&b, packet(r, &epoch, submit(&id, "Autre contenu")))
            .is_err()
    );
    let view = a.view("", 10, "", r)?;
    assert_eq!(view["rooms"][0]["unread"], 1);
    assert_eq!(view["messages"][0]["author"], b);
    assert_eq!(view["messages"].as_array().unwrap().len(), 1);
    a.receive_room(&b, packet(r, &epoch, Event::Leave))?;
    assert!(a.receive_room(&b, msg).is_err());
    a.command(json!({"cmd":"room_edit","room":r,"name":"Week-end","members":[b,c]}))
        .await?;
    assert!(a.receive_room(&b, packet(r, &epoch, Event::Join)).is_err());
    a.command(json!({"cmd":"block","peer":b})).await?;
    assert!(a.next_room(&b).is_err());
    assert_eq!(
        a.view("", 10, "", r)?["rooms"][0]["members"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn publication_boundary_and_stream_permissions_on_host() -> Result<()> {
    let (_dir, a, b, c) = host().await?;
    let r = uid();
    a.room_edit(&r, "Équipe", [b.clone()].into_iter().collect(), true)?;
    let eb = epoch(&a, &r, &b)?;
    a.receive_room(&b, packet(&r, &eb, Event::Join))?;
    let offer = |id: &str| Event::Submit {
        id: id.into(),
        text: String::new(),
        file: Some(Meta {
            name: "rapport.txt".into(),
            size: 3,
            hash: "c".repeat(64),
        }),
    };
    let (before, after) = (uid(), uid());
    a.receive_room(&b, packet(&r, &eb, offer(&before)))?;
    a.room_edit(
        &r,
        "Équipe",
        [b.clone(), c.clone()].into_iter().collect(),
        false,
    )?;
    let ec = epoch(&a, &r, &c)?;
    a.receive_room(&b, packet(&r, &eb, offer(&after)))?;
    let allowed = |id: &str| a.room_file_route(&a.0.db.lock(), &r, id, Some(&c)).is_ok();
    assert!(!allowed(&after));
    a.receive_room(&c, packet(&r, &ec, Event::Join))?;
    assert!(!allowed(&before));
    assert!(allowed(&after));
    assert!(
        a.receive_room(&c, packet(&r, &ec, Event::Revoke { id: after.clone() }))
            .is_err()
    );
    let (token, job) = a.room_stream(&r, &after, &c)?;
    a.room_edit(&r, "Équipe", [b.clone()].into_iter().collect(), false)?;
    assert!(job.stop.is_cancelled());
    a.finish_job(&token);
    assert!(!allowed(&after));
    a.room_edit(
        &r,
        "Équipe",
        [b.clone(), c.clone()].into_iter().collect(),
        false,
    )?;
    let ec = epoch(&a, &r, &c)?;
    a.receive_room(&c, packet(&r, &ec, Event::Join))?;
    assert!(!allowed(&after));
    let latest = uid();
    a.receive_room(&b, packet(&r, &eb, offer(&latest)))?;
    assert!(allowed(&latest));
    a.command(json!({"cmd":"remove","peer":b})).await?;
    assert!(!allowed(&latest));
    assert_eq!(
        a.view("", 10, "", &r)?["messages"][2]["status"],
        "cancelled"
    );
    Ok(())
}

#[tokio::test]
async fn joining_requires_consent_and_leaving_survives_local_deletion() -> Result<()> {
    let (_dir, a, b, c) = host().await?;
    let me = a.id();
    let room = uid();
    let epoch = uid();
    let invitation = packet(
        &room,
        &epoch,
        Event::Roster {
            name: "Lecture".into(),
            invitations: vec![],
            members: vec![
                Member {
                    id: b.clone(),
                    name: "Camille".into(),
                    kind: "owner".into(),
                    epoch: String::new(),
                    since: 0,
                },
                Member {
                    id: me,
                    name: "Alex".into(),
                    kind: "invited".into(),
                    epoch: String::new(),
                    since: 0,
                },
            ],
        },
    );
    a.receive_room(&b, invitation.clone())?;
    let post = packet(
        &room,
        &epoch,
        Event::Publish(Post {
            id: uid(),
            seq: 1,
            ts: now(),
            author: b.clone(),
            name: "Camille".into(),
            text: "Texte".into(),
            file: None,
            revoked: false,
        }),
    );
    assert!(a.receive_room(&b, post.clone()).is_err());
    assert!(a.receive_room(&c, invitation.clone()).is_err());
    a.room_membership(&room, "room_accept")?;
    assert!(a.receive_room(&c, post.clone()).is_err());
    a.receive_room(&b, post.clone())?;
    a.receive_room(&b, post)?;
    assert_eq!(
        a.view("", 10, "", &room)?["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    a.room_membership(&room, "room_leave")?;
    assert!(a.receive_room(&b, invitation).is_err());
    a.room_membership(&room, "room_delete")?;
    let (_n, out) = a.next_room(&b)?.unwrap();
    assert!(matches!(out.event, Event::Leave));
    assert_eq!(a.view("", 10, "", &room)?["rooms"], json!([]));
    Ok(())
}

fn admit_pair(a: &App, b: &App) -> Result<()> {
    for (app, contact) in [(a, b), (b, a)] {
        let name = contact.0.db.lock().profile()?.0;
        app.0.db.lock().0.execute(
            "INSERT INTO contacts(id,name,kind,ts) VALUES(?,?,'friend',0)",
            params![contact.id(), name],
        )?;
    }
    Ok(())
}
fn drain(a: &App, b: &App) -> Result<()> {
    while let Some((n, packet)) = a.next_room(&b.id())? {
        // Un avis de fermeture périmé peut être rejeté par un ancien invité.
        b.receive_room(&a.id(), packet)?;
        a.room_ack(n, true)?;
    }
    Ok(())
}

#[tokio::test]
async fn admission_change_stops_old_deliveries_even_if_creator_sees_them_late() -> Result<()> {
    let (_da, a, ..) = host().await?;
    let (_db, b, ..) = host().await?;
    let (_dc, c, ..) = host().await?;
    admit_pair(&a, &b)?;
    admit_pair(&a, &c)?;
    let room = uid();
    let both = BTreeSet::from([b.id(), c.id()]);
    a.room_edit(&room, "Concert", both.clone(), true)?;
    for guest in [&b, &c] {
        drain(&a, guest)?;
        guest.room_membership(&room, "room_accept")?;
        assert!(!guest.mesh_allowed(&b.id()));
        drain(guest, &a)?;
    }
    drain(&a, &b)?;
    drain(&a, &c)?;
    assert!(b.mesh_allowed(&c.id()));
    assert!(c.mesh_allowed(&b.id()));
    assert_eq!(b.0.db.lock().kind(&c.id())?, None);
    b.room_send(&room, &json!({"text":"Entre nous"}))?;
    let (_, old) = b.next_mesh(&c.id())?.unwrap();
    let mut changed = serde_json::to_value(&old)?;
    changed["body"]["text"] = json!("Autre contenu");
    assert!(
        c.receive_mesh(&b.id(), serde_json::from_value(changed)?)
            .is_err()
    );
    assert!(
        c.view("", 10, "", &room)?["messages"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    a.room_edit(&room, "Concert", BTreeSet::from([b.id()]), false)?;
    drain(&a, &b)?;
    drain(&a, &c)?;
    assert!(!b.mesh_allowed(&c.id()));
    assert!(b.next_mesh(&c.id())?.is_none());
    a.room_edit(&room, "Concert", both, false)?;
    drain(&a, &c)?;
    c.room_membership(&room, "room_accept")?;
    drain(&c, &a)?;
    drain(&a, &b)?;
    drain(&a, &c)?;
    assert!(b.mesh_allowed(&c.id()));
    assert!(c.receive_mesh(&b.id(), old).is_err());
    drain(&b, &a)?;
    drain(&a, &c)?;
    assert_eq!(
        a.view("", 10, "", &room)?["messages"][0]["text"],
        "Entre nous"
    );
    assert_eq!(c.view("", 10, "", &room)?["messages"], json!([]));
    b.room_send(&room, &json!({"text":"Après le retour"}))?;
    let (n, fresh) = b.next_mesh(&c.id())?.unwrap();
    c.receive_mesh(&b.id(), fresh.clone())?;
    c.receive_mesh(&b.id(), fresh)?;
    b.mesh_ack(n, true)?;
    assert_eq!(c.view("", 10, "", &room)?["rooms"][0]["unread"], 1);
    assert_eq!(b.view("", 10, "", &room)?["messages"][1]["status"], "sent");
    Ok(())
}
