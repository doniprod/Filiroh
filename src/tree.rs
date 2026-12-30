//! Un seul flux reprenable par dossier. Il commence par la longueur de
//! l'index JSON (u32 réseau), puis l'index, puis les fichiers dans cet ordre.
//! L'empreinte annoncée inclut les chemins, les tailles et chaque empreinte.
//! Les anciens clients refusent ce type au lieu de créer un faux fichier.
#[path = "tree/source.rs"]
mod source;
pub(super) use source::{prepare, serve};

#[path = "tree/legacy.rs"]
mod legacy;
#[path = "tree/receive.rs"]
mod receive;
#[path = "tree/stage.rs"]
mod stage;
pub(super) use receive::download;
pub(super) use stage::{discard, partial_size};

use crate::files::{self, Meta};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    io::{self, Read},
    path::{Path, PathBuf},
};

fn piece(stage: &Path, index: usize) -> PathBuf {
    stage.join(format!("{index:05}.part"))
}

pub(crate) const PREFIX: &str = "tree1:";
const MAX_HEADER: usize = 16 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub path: String,
    pub size: Option<u64>,
    pub hash: String,
}

fn validate_entries(entries: &[Entry]) -> Result<u64> {
    ensure!(
        entries.len() <= MAX_ENTRIES,
        "Trop d’éléments dans ce dossier."
    );
    let mut total = 0u64;
    let mut seen = HashSet::with_capacity(entries.len());
    let mut dirs = HashSet::new();
    for entry in entries {
        let path = entry.path.as_str();
        let leaf = if let Some((parent, leaf)) = path.rsplit_once('/') {
            ensure!(dirs.contains(parent), "Dossier parent manquant.");
            leaf
        } else {
            path
        };
        files::check_name(leaf)?;
        ensure!(
            path.split('/').count() <= MAX_DEPTH && path.encode_utf16().count() <= 30_000,
            "Chemin trop long ou arborescence trop profonde."
        );
        ensure!(
            seen.insert(path.to_lowercase()),
            "Deux éléments portent le même nom dans le dossier."
        );
        if let Some(size) = entry.size {
            ensure!(
                files::is_hex(&entry.hash, 64),
                "Empreinte de fichier invalide."
            );
            total = total
                .checked_add(size)
                .context("Dossier trop volumineux.")?;
        } else {
            ensure!(entry.hash.is_empty(), "Entrée de dossier invalide.");
            dirs.insert(path);
        }
    }
    files::check_size(total)?;
    Ok(total)
}

fn manifest(entries: &[Entry]) -> Result<(Vec<u8>, u64, String)> {
    let payload = validate_entries(entries)?;
    let mut header = vec![0; 4];
    serde_json::to_writer(&mut header, entries)?;
    ensure!(
        header.len() <= MAX_HEADER,
        "Index trop volumineux. Envoyez les sous-dossiers séparément."
    );
    let len = (header.len() - 4) as u32;
    header[..4].copy_from_slice(&len.to_be_bytes());
    let size = payload + header.len() as u64;
    files::check_size(size)?;
    let hash = format!("{PREFIX}{}", blake3::hash(&header).to_hex());
    Ok((header, size, hash))
}

fn read_index(input: &mut impl Read, meta: &Meta) -> Result<Vec<Entry>> {
    let mut n = [0; 4];
    input.read_exact(&mut n)?;
    let len = u32::from_be_bytes(n) as usize;
    ensure!(
        (2..=MAX_HEADER - 4).contains(&len) && len as u64 + 4 <= meta.size,
        "Taille d’index incorrecte."
    );
    let mut data = vec![0; len];
    input.read_exact(&mut data)?;
    let hash = blake3::Hasher::new().update(&n).update(&data).finalize();
    ensure!(
        meta.hash.strip_prefix(PREFIX) == Some(hash.to_hex().as_str()),
        "L’index reçu ne correspond pas au dossier proposé."
    );
    let entries: Vec<Entry> =
        serde_json::from_slice(&data).context("Index de dossier illisible.")?;
    let payload = validate_entries(&entries)?;
    ensure!(
        payload + len as u64 + 4 == meta.size,
        "Taille de dossier incorrecte."
    );
    Ok(entries)
}

#[cfg(target_os = "android")]
fn rename_new(src: &Path, dst: &Path) -> io::Result<()> {
    files::platform::rename_new(src, dst)
}

#[cfg(windows)]
fn rename_new(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let src = wide(src);
    let dst = wide(dst);
    // SAFETY: chemins terminés par NUL et valides pendant l'appel.
    // MoveFileW n'écrase jamais le dossier ou fichier de destination.
    if unsafe { MoveFileW(src.as_ptr(), dst.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[cfg(windows)]
    use std::fs::File;
    use tempfile::tempdir;
    const TOKEN: &str = "577a76dbc99e43b982a14714b23165cd";

    fn item(path: &str, data: Option<&[u8]>) -> Entry {
        Entry {
            path: path.to_owned(),
            size: data.map(|d| d.len() as u64),
            hash: data
                .map(|d| blake3::hash(d).to_hex().to_string())
                .unwrap_or_default(),
        }
    }

    fn sample() -> Result<(Meta, Vec<u8>)> {
        let data = vec![42u8; 512 * 1024 + 15];
        let entries = [
            item("Été", None),
            item("Été/vide", None),
            item("Été/猫.txt", Some(b"ab")),
            item("z", Some(&data)),
        ];
        let (mut bytes, size, hash) = manifest(&entries)?;
        bytes.extend_from_slice(b"ab");
        bytes.extend_from_slice(&data);
        Ok((
            Meta {
                name: "Photos.2026".to_owned(),
                size,
                hash,
            },
            bytes,
        ))
    }

    #[test]
    fn rejects_invalid_or_ambiguous_paths_and_counts() -> Result<()> {
        for name in [
            "/x",
            "//host",
            "../x",
            "..",
            "a/../x",
            r"a\..\x",
            "A/b",
            "LPT3.txt",
            "c:test",
            "Q.",
            "X ",
            "a/b:c",
            "a//b",
            "a/",
            ".filiroh-ab.part",
        ] {
            assert!(
                manifest(&[item("a", None), item(name, Some(b""))]).is_err(),
                "{name}"
            );
        }
        assert!(manifest(&[item("été", None), item("Été", None)]).is_err());
        assert!(manifest(&[item("txt", Some(b"a")), item("txt/b", None)]).is_err());
        let (mut meta, bytes) = sample()?;
        meta.size += 1;
        assert!(read_index(&mut bytes.as_slice(), &meta).is_err());
        assert!(read_index(&mut [0xffu8; 4].as_slice(), &meta).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn resumes_into_distinct_folder_and_preserves_existing_tree() -> Result<()> {
        let dir = tempdir()?;
        let (meta, data) = sample()?;
        let existing = dir.path().join(&meta.name);
        fs::create_dir(&existing)?;
        fs::write(existing.join("garder.txt"), b"garder")?;
        let part = dir.path().join(format!(".filiroh-{TOKEN}.part"));
        for offset in [2, data.len() - 96000] {
            fs::write(&part, &data[..offset])?;
            let mut tx = Vec::new();
            let input = [&[1u8], &data[offset..]].concat();
            let output = files::download(
                dir.path(),
                TOKEN,
                &meta,
                &mut tx,
                &mut input.as_slice(),
                |_| {},
            )
            .await?;
            assert_eq!(tx, (offset as u64).to_be_bytes());
            assert!(output.join("Été/vide").is_dir());
            #[cfg(windows)]
            if files::platform::named_streams(&File::open(output.join("z"))?)? {
                for name in ["z", "Été/猫.txt"] {
                    let mut zone = output.join(name).into_os_string();
                    zone.push(":Zone.Identifier");
                    assert!(fs::read_to_string(zone)?.contains("ZoneId=3"));
                }
            }
            assert_eq!(fs::read(output.join("Été/猫.txt"))?, b"ab");
            assert_eq!(fs::read(output.join("z"))?, vec![42u8; 512 * 1024 + 15]);
            assert_eq!(fs::read(existing.join("garder.txt"))?, b"garder");
            assert!(!part.exists());
        }
        assert!(dir.path().join("Photos.2026 (1)").is_dir());
        assert!(dir.path().join("Photos.2026 (2)").is_dir());
        Ok(())
    }

    #[tokio::test]
    async fn empty_root_and_corrupt_index_or_payload_never_publish_partial_data() -> Result<()> {
        let dir = tempdir()?;
        let (meta, data) = sample()?;
        for pos in [4, data.len() - 1] {
            let mut input = [&[1u8], data.as_slice()].concat();
            input[1 + pos] ^= 1;
            assert!(
                files::download(
                    dir.path(),
                    TOKEN,
                    &meta,
                    &mut Vec::new(),
                    &mut input.as_slice(),
                    |_| {}
                )
                .await
                .is_err()
            );
            assert_eq!(files::partial_size(dir.path(), TOKEN), 0);
            assert!(!dir.path().join(&meta.name).exists());
        }
        let (mut bytes, size, hash) = manifest(&[])?;
        bytes.insert(0, 1);
        let empty = Meta {
            name: "Vide".into(),
            size,
            hash,
        };
        let path = files::download(
            dir.path(),
            TOKEN,
            &empty,
            &mut Vec::new(),
            &mut bytes.as_slice(),
            |_| {},
        )
        .await?;
        assert!(path.is_dir() && fs::read_dir(path)?.next().is_none());
        Ok(())
    }
}
