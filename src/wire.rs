//! Each control request occupies one authenticated bidirectional QUIC stream.
//! Fetch continues with the resumable byte stream specified in files.rs.
use crate::{
    App,
    files::{self, Meta},
    now, valid_name, valid_text,
};
use anyhow::{Context, Result, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use rusqlite::params;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use tokio::time::timeout;

pub const ALPN: &[u8] = b"filiroh/1";
const MAX_FRAME: usize = 65536;
const DEADLINE: Duration = Duration::from_secs(12);

#[derive(Serialize, Deserialize)]
pub enum Request {
    Withdraw,
    Hello {
        name: String,
        invite: bool,
        friend: bool,
        #[serde(default)]
        rooms: bool,
        // Absent chez les versions antérieures à 0.6. Une chaîne vide
        // indique qu'aucune photo de l'interlocuteur n'est en cache.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        photo_hash: Option<String>,
    },
    Deliver {
        id: String,
        text: String,
        file: Option<Meta>,
    },
    Receipt {
        id: String,
        status: String,
    },
    Fetch {
        id: String,
    },
    Room(crate::rooms::Envelope),
    MeshHello,
    MeshPhoto {
        photo_hash: String,
    },
    Mesh(crate::rooms::Direct),
    RoomFetch {
        room: String,
        id: String,
    },
}
#[derive(Serialize, Deserialize)]
pub enum Reply {
    Hello {
        name: String,
        friend: bool,
        #[serde(default)]
        rooms: bool,
        // Absence = inchangé. Chaîne vide = suppression explicite.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        photo: Option<String>,
    },
    Photo(String),
    Ok,
    Denied,
}

async fn read<T: DeserializeOwned>(rx: &mut RecvStream) -> Result<T> {
    let mut len = [0u8; 4];
    rx.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    ensure!(len <= MAX_FRAME, "Trame trop longue.");
    let mut data = vec![0; len];
    rx.read_exact(&mut data).await?;
    Ok(serde_json::from_slice(&data)?)
}

fn frame(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut bytes = vec![0; 4];
    serde_json::to_writer(&mut bytes, value)?;
    let len = bytes.len() - 4;
    ensure!(len <= MAX_FRAME, "Trame trop longue.");
    bytes[..4].copy_from_slice(&(len as u32).to_be_bytes());
    Ok(bytes)
}

async fn write<T: Serialize>(tx: &mut SendStream, value: &T) -> Result<()> {
    tx.write_all(&frame(value)?).await?;
    Ok(())
}

pub async fn receive(rx: &mut RecvStream) -> Result<Request> {
    timeout(DEADLINE, read(rx)).await?
}
pub async fn reply(tx: &mut SendStream, msg: Reply) -> Result<()> {
    timeout(DEADLINE, write(tx, &msg)).await?
}

pub async fn call(c: &Connection, req: Request) -> Result<(Reply, SendStream, RecvStream)> {
    timeout(DEADLINE, async {
        let (mut tx, mut rx) = c.open_bi().await?;
        write(&mut tx, &req).await?;
        if !matches!(req, Request::Fetch { .. } | Request::RoomFetch { .. }) {
            tx.finish()?;
        }
        let response = read(&mut rx).await?;
        Ok((response, tx, rx))
    })
    .await
    .context("Le contact ne répond pas.")?
}

/// Même séquence d'octets que les versions précédentes. L'expéditeur
/// n'a pas besoin d'attendre un aller-retour pour connaître la reprise.
/// Il contrôle toujours l'autorisation avant de lire cette position.
pub(crate) async fn fetch(
    c: &Connection,
    req: Request,
    offset: u64,
) -> Result<(Reply, RecvStream)> {
    ensure!(
        matches!(req, Request::Fetch { .. } | Request::RoomFetch { .. }),
        "Requête de fichier incorrecte."
    );
    let mut bytes = frame(&req)?;
    bytes.extend_from_slice(&offset.to_be_bytes());
    timeout(DEADLINE, async {
        let (mut tx, mut rx) = c.open_bi().await?;
        tx.write_all(&bytes).await?;
        tx.finish()?;
        Ok((read(&mut rx).await?, rx))
    })
    .await
    .context("Le contact ne répond pas.")?
}

pub(crate) fn check_id(id: &str) -> Result<()> {
    ensure!(
        id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
        "Identifiant du message incorrect."
    );
    Ok(())
}

impl App {
    // L'empreinte est celle de notre propre photo, telle que le pair la
    // connaît. Le JPEG n'est chargé qu'en cas de changement.
    pub(crate) fn photo_update(&self, peer: &str, known: &str) -> Option<String> {
        if (!known.is_empty() && !files::is_hex(known, 64))
            || self.photo_hash(&self.id()).ok()? == known
        {
            return None;
        }
        let data = self.local_photo().ok()?;
        self.photo_allowed(peer).then_some(data)
    }

    pub(crate) fn greeting(&self, peer: &str) -> Result<Request> {
        let db = self.0.db.lock();
        let (kind, invited): (String, bool) = db.0.query_row(
            "SELECT kind,invited FROM contacts WHERE id=?",
            [peer],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(
            matches!(kind.as_str(), "friend" | "outgoing"),
            "Invitation inattendue."
        );
        let name = db.profile()?.0;
        drop(db);
        Ok(Request::Hello {
            name,
            invite: kind == "outgoing" && !invited,
            friend: kind == "friend",
            rooms: true,
            photo_hash: if kind == "friend" {
                self.photo_hash(peer).ok()
            } else {
                None
            },
        })
    }

    pub(crate) fn welcome(
        &self,
        peer: &str,
        name: String,
        invite: bool,
        friend: bool,
        photo_hash: Option<String>,
    ) -> Result<Reply> {
        valid_name(&name)?;
        let db = self.0.db.lock();
        let mutual = match db.kind(peer)?.as_deref() {
            None if invite => {
                let pending: i64 = db.0.query_row(
                    "SELECT count(*) FROM contacts WHERE kind='incoming'",
                    [],
                    |r| r.get(0),
                )?;
                ensure!(pending < 64, "Trop de demandes en attente.");
                db.0.execute(
                    "INSERT INTO contacts(id,name,kind,ts) VALUES(?,?,'incoming',?)",
                    params![peer, name, now()],
                )?;
                false
            }
            Some("incoming") => false,
            Some("friend") => true,
            Some("outgoing") if invite || friend => true,
            _ => return Ok(Reply::Denied),
        };
        // A request alone must not disclose our nickname or allow other operations.
        let name = if mutual {
            db.0.execute("UPDATE contacts SET kind='friend',name=? WHERE id=? AND (kind!='friend' OR name!=?)",params![name,peer,name])?;
            db.profile()?.0
        } else {
            String::new()
        };
        drop(db);
        let photo = if mutual {
            photo_hash
                .as_deref()
                .and_then(|hash| self.photo_update(peer, hash))
        } else {
            None
        };
        Ok(Reply::Hello {
            name,
            friend: mutual,
            rooms: true,
            photo,
        })
    }

    pub(crate) fn welcomed(&self, peer: &str, name: &str, friend: bool) -> Result<()> {
        let db = self.0.db.lock();
        if friend {
            valid_name(name)?;
            db.0.execute("UPDATE contacts SET kind='friend',name=? WHERE id=? AND kind IN ('outgoing','friend')
                        AND (kind!='friend' OR name!=?)",params![name,peer,name])?;
        } else {
            db.0.execute(
                "UPDATE contacts SET invited=1 WHERE id=? AND kind='outgoing' AND invited=0",
                [peer],
            )?;
        }
        Ok(())
    }

    pub(crate) fn delivery(
        &self,
        peer: &str,
        id: &str,
        text: &str,
        file: Option<&Meta>,
    ) -> Result<()> {
        check_id(id)?;
        if let Some(meta) = file {
            files::validate(meta)?;
            ensure!(text.is_empty(), "Offre incorrecte.");
        } else {
            valid_text(text)?;
        }
        self.0.db.lock().deliver(peer, id, text, file)
    }

    pub(crate) fn receipt(&self, peer: &str, id: &str, status: &str) -> Result<()> {
        check_id(id)?;
        let mine = match status {
            "cancelled" => false,
            "declined" | "done" => true,
            _ => anyhow::bail!("Accusé inconnu."),
        };
        let token = {
            let db = self.0.db.lock();
            db.friend(peer)?;
            let Ok(m) = db.message(peer, id) else {
                return Ok(());
            };
            ensure!(m.mine == mine && m.file.is_some(), "Accusé incohérent.");
            let changed = db.0.execute(
                "UPDATE messages SET status=?,pending=0,error='' WHERE token=?
                AND status IN ('offered','queued','transferring','paused','failed')",
                params![status, m.token],
            )?;
            if changed == 0 {
                return Ok(());
            }
            m.token
        };
        if !mine {
            self.stop_peer("", &[token]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn private_and_room_fetch_send_the_exact_offset_before_the_reply() -> Result<()> {
        use iroh::{
            Endpoint, RelayMode,
            endpoint::{BindOpts, presets},
        };
        use std::net::SocketAddr;
        async fn local() -> Result<Endpoint> {
            let opts = BindOpts::default().set_prefix_len(8).set_is_required(true);
            Ok(Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .clear_ip_transports()
                .bind_addr_with_opts(SocketAddr::from(([127, 0, 0, 1], 0)), opts)?
                .alpns(vec![ALPN.to_vec()])
                .bind()
                .await?)
        }
        let (a, b) = tokio::try_join!(local(), local())?;
        let (server, client) = tokio::try_join!(
            async { anyhow::Ok(a.accept().await.context("Connexion absente.")?.await?) },
            async { anyhow::Ok(b.connect(a.addr(), ALPN).await?) }
        )?;
        for (request, offset) in [
            (Request::Fetch { id: crate::uid() }, 0u64),
            (
                Request::RoomFetch {
                    room: crate::uid(),
                    id: crate::uid(),
                },
                (1 << 35) + 723,
            ),
        ] {
            let expected = serde_json::to_value(&request)?;
            // Le serveur diffère volontairement la réponse jusqu'au FIN.
            // Attendre Ok avant l'offset bloquerait les deux côtés.
            let respond = async {
                let (mut tx, mut rx) = server.accept_bi().await?;
                assert_eq!(serde_json::to_value(receive(&mut rx).await?)?, expected);
                assert_eq!(rx.read_to_end(8).await?, offset.to_be_bytes());
                reply(&mut tx, Reply::Ok).await?;
                tx.write_all(&[1, 42]).await?;
                tx.finish()?;
                anyhow::Ok(())
            };
            let ((), (ack, mut rx)) = timeout(Duration::from_secs(5), async {
                tokio::try_join!(respond, fetch(&client, request, offset))
            })
            .await??;
            assert!(matches!(ack, Reply::Ok));
            assert_eq!(rx.read_to_end(2).await?, [1, 42]);
        }
        tokio::join!(a.close(), b.close());
        Ok(())
    }

    #[tokio::test]
    async fn only_an_authorized_stale_cache_receives_a_photo() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let app = App::open(dir.path().into(), dir.path().join("reçus")).await?;
        let path = dir.path().join("profil.png");
        image::RgbImage::new(8, 8).save(&path)?;
        let photo = App::prepare_photo(&path)?;
        let jpeg = crate::photo::decode(&photo)?;
        let me = app.id();
        let peer = "a".repeat(64);
        crate::photo::save(&app.0.db.lock().0, &me, &jpeg)?;
        let hello = |hash: Option<String>| app.welcome(&peer, "Alice".into(), true, false, hash);
        assert!(matches!(
            hello(Some(String::new()))?,
            Reply::Hello {
                photo: None,
                friend: false,
                ..
            }
        ));
        assert_eq!(app.photo_update(&peer, ""), None);
        app.0
            .db
            .lock()
            .0
            .execute("UPDATE contacts SET kind='friend' WHERE id=?", [&peer])?;
        assert!(
            matches!(hello(Some(String::new()))?, Reply::Hello { photo: Some(data), .. } if data == photo)
        );
        let known = app.photo_hash(&me)?;
        let writes = app.0.db.lock().0.total_changes();
        for hash in [Some(known.clone()), None] {
            assert!(matches!(hello(hash)?, Reply::Hello { photo: None, .. }));
        }
        assert_eq!(writes, app.0.db.lock().0.total_changes());
        crate::photo::save(&app.0.db.lock().0, &me, &[])?;
        assert_eq!(app.photo_update(&peer, &known), Some(String::new()));
        app.0
            .db
            .lock()
            .0
            .execute("UPDATE contacts SET kind='blocked' WHERE id=?", [&peer])?;
        assert_eq!(app.photo_update(&peer, &known), None);
        Ok(())
    }

    #[test]
    fn older_greetings_omit_photo_fields_and_never_request_a_removal() -> Result<()> {
        let legacy = json!({"Hello":{"name":"Alice", "friend":true, "rooms":true, "invite":false}});
        let hello = serde_json::from_value::<Request>(legacy.clone())?;
        assert!(matches!(
            hello,
            Request::Hello {
                photo_hash: None,
                ..
            }
        ));
        assert_eq!(serde_json::to_value(hello)?, legacy);

        let legacy = json!({"Hello":{"name":"Benoît","friend":true,"rooms":true}});
        let reply = serde_json::from_value::<Reply>(legacy.clone())?;
        assert!(matches!(reply, Reply::Hello { photo: None, .. }));
        assert_eq!(serde_json::to_value(reply)?, legacy);
        let clear = Reply::Hello {
            name: "Benoît".into(),
            friend: true,
            rooms: true,
            photo: Some(String::new()),
        };
        assert_eq!(serde_json::to_value(clear)?["Hello"]["photo"], "");
        assert_eq!(serde_json::to_value(Request::MeshHello)?, "MeshHello");
        assert_eq!(serde_json::to_value(Reply::Ok)?, "Ok");
        Ok(())
    }
}
