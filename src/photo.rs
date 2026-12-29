//! La sélection reste sur ce PC. Seule une miniature carrée sans métadonnées
//! est conservée et synchronisée avec les contacts ou membres autorisés.
use crate::{App, Db};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageReader,
    codecs::jpeg::JpegEncoder,
    imageops::{self, FilterType},
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    collections::HashMap,
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

const INPUT_LIMIT: u64 = 20 * 1024 * 1024;
const SIDE: u32 = 160;
const JPEG_LIMIT: usize = 24 * 1024;

fn thumbnail(bytes: &[u8]) -> Result<String> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0
            && h > 0
            && u64::from(w) * u64::from(h) <= 40_000_000
            && decoder.total_bytes() <= 160 * 1024 * 1024,
        "Image trop grande."
    );
    let orientation = decoder.orientation()?;
    let side = w.min(h);
    let original = DynamicImage::from_decoder(decoder)?;
    // Vue sur le centre de l'image, sans seconde copie à la résolution de la photo.
    let square = original.view((w - side) / 2, (h - side) / 2, side, side);
    let mut scaled =
        DynamicImage::ImageRgba8(imageops::resize(&*square, SIDE, SIDE, FilterType::Triangle));
    drop(original);
    scaled.apply_orientation(orientation);
    let rgba = scaled.into_rgba8();
    let rgb = image::RgbImage::from_fn(SIDE, SIDE, |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let alpha = u16::from(a);
        image::Rgb(
            [r, g, b].map(|v| ((u16::from(v) * alpha + 240 * (255 - alpha) + 127) / 255) as u8),
        )
    });
    let mut jpeg = Vec::new();
    for quality in [86, 74, 60, 45] {
        jpeg.clear();
        JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&rgb)?;
        if jpeg.len() <= JPEG_LIMIT {
            return Ok(STANDARD.encode(jpeg));
        }
    }
    anyhow::bail!("Impossible de réduire cette photo.")
}

pub(super) fn decode(encoded: &str) -> Result<Vec<u8>> {
    if encoded.is_empty() {
        return Ok(Vec::new());
    }
    ensure!(
        encoded.len() <= JPEG_LIMIT / 3 * 4,
        "Photo trop volumineuse."
    );
    let bytes = STANDARD.decode(encoded).context("Photo incorrecte.")?;
    let decoder = image::codecs::jpeg::JpegDecoder::new(Cursor::new(&bytes))
        .context("Photo JPEG incorrecte.")?;
    ensure!(
        decoder.dimensions() == (SIDE, SIDE),
        "Dimensions de la photo incorrectes."
    );
    DynamicImage::from_decoder(decoder).context("Photo JPEG illisible.")?;
    Ok(bytes)
}

pub(super) fn save(db: &Connection, peer: &str, data: &[u8]) -> Result<()> {
    if data.is_empty() {
        db.execute("DELETE FROM photos WHERE peer=?", [peer])?;
    } else {
        db.execute(
            "INSERT INTO photos(peer,hash,jpeg) VALUES(?,?,?)
            ON CONFLICT(peer) DO UPDATE SET hash=excluded.hash,jpeg=excluded.jpeg
            WHERE photos.hash!=excluded.hash",
            params![peer, blake3::hash(data).to_hex().as_str(), data],
        )?;
    }
    Ok(())
}

impl App {
    pub fn prepare_photo(path: &Path) -> Result<String> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(INPUT_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= INPUT_LIMIT,
            "Choisissez une image de 20 Mio au maximum."
        );
        thumbnail(&bytes)
            .context("Choisissez une image JPEG, PNG ou WebP lisible, de 40 mégapixels maximum.")
    }

    fn photo_permission(&self, db: &Db, peer: &str) -> bool {
        db.friend(peer).is_ok() || self.mesh_allowed_db(&db.0, peer)
    }

    pub(crate) fn photo_allowed(&self, peer: &str) -> bool {
        self.photo_permission(&self.0.db.lock(), peer)
    }

    pub(crate) fn save_remote_photo(&self, peer: &str, data: &str) -> Result<()> {
        let jpeg = decode(data)?;
        let db = self.0.db.lock();
        ensure!(
            peer != self.id() && self.photo_permission(&db, peer),
            "Contact indisponible."
        );
        save(&db.0, peer, &jpeg)
    }

    pub(crate) fn photo_hash(&self, peer: &str) -> Result<String> {
        Ok(self
            .0
            .db
            .lock()
            .0
            .prepare_cached("SELECT hash FROM photos WHERE peer=?")?
            .query_row([peer], |r| r.get(0))
            .optional()?
            .unwrap_or_default())
    }

    pub(crate) fn local_photo(&self) -> Result<String> {
        Ok(self
            .0
            .db
            .lock()
            .0
            .prepare_cached("SELECT jpeg FROM photos WHERE peer=?")?
            .query_row([self.id()], |r| r.get::<_, Vec<u8>>(0))
            .optional()?
            .map(|jpeg| STANDARD.encode(jpeg))
            .unwrap_or_default())
    }

    // L'interface charge chaque miniature par son empreinte, une seule fois
    // même si son auteur apparaît dans plusieurs discussions.
    pub fn photo_jpeg(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        if !crate::files::is_hex(hash, 64) {
            return Ok(None);
        }
        let db = self.0.db.lock();
        let mut stmt =
            db.0.prepare_cached("SELECT peer,jpeg FROM photos WHERE hash=?")?;
        let mut rows = stmt.query([hash])?;
        while let Some(row) = rows.next()? {
            let peer: String = row.get(0)?;
            if peer == self.id() || self.photo_permission(&db, &peer) {
                return Ok(Some(row.get(1)?));
            }
        }
        Ok(None)
    }

    pub(super) fn visible_photos(&self, db: &Db, me: &str) -> Result<HashMap<String, String>> {
        let mut stmt = db.0.prepare_cached(
            "SELECT p.peer,p.hash,c.kind='friend'
            FROM photos p LEFT JOIN contacts c ON c.id=p.peer",
        )?;
        let mut rows = stmt.query([])?;
        let mut result = HashMap::new();
        while let Some(row) = rows.next()? {
            let peer: String = row.get(0)?;
            if peer == me
                || row.get::<_, Option<bool>>(2)? == Some(true)
                || self.mesh_allowed_db(&db.0, &peer)
            {
                result.insert(peer, row.get(1)?);
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn center_crop_normalizes_images_and_rejects_bad_inputs() -> Result<()> {
        let home = tempdir()?;
        let path = home.path().join("photo.png");
        let source = image::RgbaImage::from_fn(900, 300, |x, _| {
            if (300..600).contains(&x) {
                image::Rgba([4u8, 100, 170, 255])
            } else {
                image::Rgba([255, 0, 0, 255])
            }
        });
        for ext in ["png", "webp", "jpg"] {
            let file = path.with_extension(ext);
            image::DynamicImage::ImageRgba8(source.clone()).save(&file)?;
            let encoded = App::prepare_photo(&file)?;
            let jpeg = decode(&encoded)?;
            assert!(jpeg.len() <= JPEG_LIMIT);
            let image = image::load_from_memory(&jpeg)?.to_rgb8();
            assert_eq!(image.dimensions(), (SIDE, SIDE));
            assert!(image.get_pixel(10, 70)[0] < 20);
        }
        assert!(decode("invalide").is_err());
        assert!(decode(&STANDARD.encode(std::fs::read(path.with_extension("jpg"))?)).is_err());
        assert!(decode(&"a".repeat(32769)).is_err());
        assert!(thumbnail(b"pas une image").is_err());
        let file = File::create(path.with_extension("bin"))?;
        file.set_len(INPUT_LIMIT + 1)?;
        assert!(App::prepare_photo(&path.with_extension("bin")).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn persist_only_valid_photos_and_keep_them_on_ordinary_edits() -> Result<()> {
        let dir = tempdir()?;
        let root = dir.path();
        let image = root.join("photo.png");
        image::RgbImage::new(120, 250).save(&image)?;
        let data = App::prepare_photo(&image)?;
        let open = || App::open(root.to_owned(), root.join("reçus"));
        let app = open().await?;
        app.command(json!({"cmd":"profile","name":"Sam","internet":false,"photo":data}))
            .await?;
        let id = app.id();
        let hash = app.photo_hash(&id)?;
        let jpeg = app.photo_jpeg(&hash)?.unwrap();
        assert_eq!(hash, blake3::hash(&jpeg).to_hex().as_str());
        assert!(
            app.command(json!({"cmd":"profile","name":"Test","internet":false,"photo":"***"}))
                .await
                .is_err()
        );
        assert!(app.save_remote_photo(&id, "").is_err());
        assert!(app.save_remote_photo("inconnu", &data).is_err());
        assert!(app.photo_jpeg("../filiroh.sqlite3")?.is_none());
        assert_eq!(app.state("", 10, "")?["me"]["name"], "Sam");
        app.command(json!({"cmd":"profile","name":"Max","internet":false}))
            .await?;
        app.shutdown().await;
        drop(app);
        let app = open().await?;
        let view = app.state("", 10, "")?;
        assert_eq!(view["me"]["name"], "Max");
        assert_eq!(view["me"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(view["photos"][&id], hash);
        assert!(!view.to_string().contains(&data));
        assert_eq!(app.local_photo()?, data);
        app.command(json!({"cmd":"profile","name":"Max","internet":false,"photo":""}))
            .await?;
        assert!(app.photo_jpeg(&hash)?.is_none());
        app.shutdown().await;
        Ok(())
    }
}
