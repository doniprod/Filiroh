//! Mesure de bout en bout de la commande d'état, jusqu'au JSON pour la WebView.
//! Toutes les données restent dans un dossier temporaire, sans démarrage du réseau.
use anyhow::{Result, ensure};
use filiroh::App;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::time::Instant;

fn seed(conn: &Connection) -> Result<()> {
    conn.execute_batch("
    BEGIN;
    UPDATE profile SET name='Mesure';
    CREATE TEMP TABLE ids AS WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<2000)
        SELECT i,printf('%064x',i) AS peer,printf('%032x',i) AS id FROM seq;
    INSERT INTO contacts(id,name,kind,ts) SELECT peer,'Contact '||i,'friend',i FROM ids WHERE i<=150;
    INSERT INTO messages(peer,id,token,mine,ts,text,status)
        SELECT printf('%064x',1),id,id,i%2,i,printf('Message %d %0256d',i,0),'sent' FROM ids;
    INSERT INTO rooms SELECT id,'moi','Discussion '||i,'owner',id,i FROM ids WHERE i<=36;
    INSERT INTO room_members
        SELECT r.id,c.peer,'Contact '||c.i,'joined',c.id,0 FROM ids r CROSS JOIN ids c WHERE r.i<=36 AND c.i<=24;
    INSERT INTO room_members SELECT id,'moi','Mesure','owner','',0 FROM rooms;
    INSERT INTO room_posts(room,id,token,mine,author,name,seq,ts,text,status)
        SELECT printf('%032x',1),id,id,0,printf('%064x',1),'Contact 1',i,i,
        printf('Message %d %0256d',i,0),'received' FROM ids;
    INSERT INTO contact_groups VALUES('g',NULL,'Travail','travail');
    INSERT INTO group_members SELECT 'g',peer FROM ids WHERE i<=50;
    CREATE TEMP TABLE envois AS SELECT b.id AS batch,c.peer,printf('%032x',3000+100*b.i+c.i) AS token,b.i AS ts
        FROM ids b CROSS JOIN ids c WHERE b.i<=100 AND c.i<=50;
    INSERT INTO messages(peer,id,token,mine,ts,text,status)
        SELECT peer,token,token,1,ts,printf('Diffusion %d %0256d',ts,0),'sent' FROM envois;
    INSERT INTO group_deliveries SELECT token,'g',batch FROM envois;
    COMMIT;")?;
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let app = App::open(dir.path().into(), dir.path().join("reçus")).await?;
    let conn = Connection::open(dir.path().join("filiroh.sqlite3"))?;
    seed(&conn)?;
    if std::env::args().nth(1).as_deref() == Some("--historique") {
        // Même vue et mêmes écritures pour les deux variantes. Comparer les
        // messages reconstitués à une lecture intégrale après chaque changement.
        println!("mode,essai,microsecondes,octets");
        let mut req = json!({"cmd":"state","room":format!("{:032x}",1),
            "limit":2000,"progressOnly":true,"historyDelta":true,"rosterDelta":true,"since":""});
        let mut baseline = req.clone();
        baseline.as_object_mut().unwrap().remove("since");
        let mut members = std::collections::HashMap::<String, Value>::new();
        let mut rows: Vec<Value> = Vec::new();
        for i in 0..=24 {
            conn.execute(
                "UPDATE room_posts SET text=? WHERE seq=2000",
                [format!("Dernier message {i}")],
            )?;
            let start = Instant::now();
            let (response, _) = app.state_json(&req)?;
            let elapsed = start.elapsed().as_micros();
            let mut result: Value = serde_json::from_str(&response)?;
            let mode = if let Some(reuse) = result.get("reuse") {
                let from = reuse["from"].as_u64().unwrap() as usize;
                let count = reuse["count"].as_u64().unwrap() as usize;
                rows = rows[from..from + count].to_vec();
                "partiel"
            } else {
                rows.clear();
                "complet"
            };
            rows.extend(result["messages"].as_array().unwrap().iter().cloned());
            req["since"] = result["revision"].clone();
            let check: Value = serde_json::from_str(&app.state_json(&baseline)?.0)?;
            for room in result["rooms"].as_array_mut().unwrap() {
                let id = room["id"].as_str().unwrap().to_owned();
                if let Some(list) = room.get("members") {
                    members.insert(id, list.clone());
                } else {
                    room["members"] = members[&id].clone();
                }
            }
            ensure!(result["rooms"] == check["rooms"]);
            ensure!(rows.len() == 2000 && &rows == check["messages"].as_array().unwrap());
            if i > 0 {
                println!("{mode},{i},{elapsed},{}", response.len());
            }
        }
        app.shutdown().await;
        return Ok(());
    }
    let scenarios = [
        ("accueil", json!({})),
        ("prive_100", json!({"peer":format!("{:064x}",1)})),
        (
            "salon_2000",
            json!({"room":format!("{:032x}",1),"limit":2000}),
        ),
        ("diffusion_5000", json!({"group":"g"})),
    ];
    println!("vue,mode,mediane_us,p95_us,octets_json");
    for (name, mut request) in scenarios {
        request["cmd"] = json!("state");
        request["since"] = json!("");
        let initial = app.command(request.clone()).await?;
        ensure!(initial["rooms"].as_array().unwrap().len() == 36);
        ensure!(initial["contacts"].as_array().unwrap().len() == 150);
        if name == "salon_2000" {
            ensure!(initial["messages"].as_array().unwrap().len() == 2000);
        }
        if name == "diffusion_5000" {
            ensure!(initial["broadcasts"].as_array().unwrap().len() == 100);
        }
        for mode in ["complet", "stable"] {
            let mut times = vec![];
            let mut size = 0;
            let mut revision = Value::String(String::new());
            for i in 0..45 {
                if mode == "stable" {
                    request["since"] = revision.clone();
                }
                let cmd = request.clone();
                let start = Instant::now();
                let (js, unread) = app.state_json(&cmd)?;
                size = std::hint::black_box(js.len());
                let elapsed = start.elapsed().as_nanos();
                ensure!(unread.is_none() == (mode == "stable" && i > 0));
                if mode == "stable" && i == 0 {
                    revision = serde_json::from_str::<Value>(&js)?["revision"].clone();
                }
                if i >= 5 {
                    times.push(elapsed);
                }
            }
            times.sort_unstable();
            println!(
                "{name},{mode},{:.2},{:.2},{size}",
                (times[19] + times[20]) as f64 / 2000.,
                times[37] as f64 / 1000.
            );
        }
    }
    app.shutdown().await;
    Ok(())
}
