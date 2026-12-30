//! Conversion des réceptions de dossiers 0.6.0. Tant que l'ancien fichier
//! dépasse l'index, son préfixe reste la seule référence pour une reprise.
//! En cas d'interruption, l'appelant écarte les pièces avant de recommencer.
use super::{Entry, piece};
use crate::files::{self, platform};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom::Start, Write},
    path::Path,
};

const BLOCK: usize = 4 * 1024 * 1024;

pub(super) fn migrate(
    legacy: &mut File,
    stage: &Path,
    entries: &[Entry],
    header: u64,
    cancelled: &impl Fn() -> bool,
) -> Result<()> {
    convert::<BLOCK>(legacy, stage, entries, header, cancelled)
        .context("Impossible de convertir l’ancienne réception du dossier.")
}

fn convert<const N: usize>(
    legacy: &mut File,
    stage: &Path,
    entries: &[Entry],
    header: u64,
    cancelled: &impl Fn() -> bool,
) -> Result<()> {
    const { assert!(N > 0 && N <= BLOCK) };
    // L'index et les verrous des répertoires sont gérés par l'appelant.
    files::check_directory(stage)?;
    ensure!(
        fs::read_dir(stage)?.next().is_none(),
        "Le dossier de conversion n’est pas vide."
    );
    let received = legacy.metadata()?.len();
    let mut start = entries
        .iter()
        .filter_map(|entry| entry.size)
        .try_fold(header, u64::checked_add)
        .context("Dossier trop volumineux.")?;
    ensure!(
        received >= header && received <= start,
        "Taille de la réception précédente incorrecte."
    );
    let path = stage.join("migration.tmp");
    let mut options = File::options();
    options.read(true).write(true).create_new(true);
    platform::configure(&mut options, true);
    let mut buffer = vec![0; 2 * N];
    let (left, right) = buffer.split_at_mut(N);
    let block = N as u64;
    for (index, entry) in entries.iter().enumerate().rev() {
        let Some(size) = entry.size else { continue };
        start -= size;
        let len = size.min(received.saturating_sub(start));
        if len == 0 {
            continue;
        }
        ensure!(!cancelled(), "Réception interrompue.");
        let mut out = options.open(&path)?;
        platform::protect(&out, &path)?;

        // La tête (de 1 octet à 4 Mio) reste aussi dans
        // l'original jusqu'au renommage. Le reste est un nombre entier
        // de blocs. Un seul bloc supplémentaire coexiste avec la tête.
        let head = (len - 1) % block + 1;
        copy_block(legacy, start, &mut out, &mut left[..head as usize])?;
        let mut remaining = len;
        while remaining > head {
            ensure!(!cancelled(), "Réception interrompue.");
            remaining -= block;
            copy_block(legacy, start + remaining, &mut out, left)?;
            out.sync_data()?;
            legacy.set_len(start + remaining)?;
            allocate(legacy, start + remaining)?;
        }

        // Les blocs entiers ont été déposés du dernier au premier.
        // Les échanger par paires sans autre allocation sur disque.
        let (mut front, mut back) = (head, len);
        while back - front > block {
            ensure!(!cancelled(), "Réception interrompue.");
            back -= block;
            out.seek(Start(front))?;
            out.read_exact(left)?;
            out.seek(Start(back))?;
            out.read_exact(right)?;
            out.seek(Start(front))?;
            out.write_all(right)?;
            out.seek(Start(back))?;
            out.write_all(left)?;
            front += block;
        }
        out.sync_all()?;
        ensure!(!cancelled(), "Réception interrompue.");
        platform::rename(&out, &path, &piece(stage, index))?;
        legacy.set_len(start)?;
        allocate(legacy, start)?;
    }
    Ok(())
}

fn copy_block(input: &mut File, start: u64, out: &mut File, buffer: &mut [u8]) -> Result<()> {
    input.seek(Start(start))?;
    input.read_exact(buffer)?;
    let end = out.stream_position()? + buffer.len() as u64;
    allocate(out, end)?;
    out.write_all(buffer)?;
    Ok(())
}

// Sur NTFS, réduire la longueur logique seule peut laisser les blocs alloués
// jusqu’à la fermeture du fichier. Ne réserver que la fin du bloc à écrire
// et libérer la queue de l’ancienne réception après chaque troncature.
fn allocate(file: &File, len: u64) -> Result<()> {
    match platform::allocate(file, len) {
        Err(err) if err.kind() == std::io::ErrorKind::Unsupported => Ok(()),
        result => result.context("Impossible d’ajuster l’espace de la réception précédente."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use tempfile::{TempDir, tempdir};

    fn setup(bytes: &[u8]) -> Result<(TempDir, File)> {
        let dir = tempdir()?;
        fs::create_dir(dir.path().join("parts"))?;
        let mut options = File::options();
        options.read(true).write(true).create_new(true);
        platform::configure(&mut options, true);
        let mut legacy = options.open(dir.path().join("old.part"))?;
        legacy.write_all(bytes)?;
        Ok((dir, legacy))
    }

    fn entry(size: Option<u64>) -> Entry {
        Entry {
            path: String::new(),
            size,
            hash: String::new(),
        }
    }

    #[test]
    fn preserves_file_indices_and_partial_tail() -> Result<()> {
        let entries = [None, Some(40), Some(0), None, Some(48), Some(12)].map(entry);
        // 5 octets d'index, 40 complets, 35 sur 48. Les permutations
        // couvrent un nombre pair de blocs et une tête non alignée.
        let bytes: Vec<u8> = (0..80).collect();
        let (dir, mut legacy) = setup(&bytes)?;
        let parts = dir.path().join("parts");
        convert::<8>(&mut legacy, &parts, &entries, 5, &|| false)?;
        assert_eq!(legacy.metadata()?.len(), 5);
        assert_eq!(fs::read_dir(&parts)?.count(), 2);
        assert_eq!(fs::read(piece(&parts, 1))?, &bytes[5..45]);
        assert_eq!(fs::read(piece(&parts, 4))?, &bytes[45..]);
        Ok(())
    }

    #[test]
    fn every_interruption_keeps_a_reusable_prefix() -> Result<()> {
        let entries = [entry(Some(60))];
        let bytes: Vec<u8> = (0..50).collect();
        let mut completed = false;
        // Interrompre avant chaque copie, échange ou publication.
        for stop in 0..16 {
            let (dir, mut legacy) = setup(&bytes)?;
            let parts = dir.path().join("parts");
            let calls = Cell::new(0);
            let cancel = || calls.replace(calls.get() + 1) == stop;
            if convert::<8>(&mut legacy, &parts, &entries, 5, &cancel).is_ok() {
                assert_eq!(fs::read(piece(&parts, 0))?, &bytes[5..]);
                completed = true;
                break;
            }
            assert!(!piece(&parts, 0).try_exists()?);
            legacy.rewind()?;
            let mut prefix = Vec::new();
            legacy.read_to_end(&mut prefix)?;
            assert!(prefix.len() > 5 && bytes.starts_with(&prefix));
            let retry = dir.path().join("retry");
            fs::create_dir(&retry)?;
            convert::<8>(&mut legacy, &retry, &entries, 5, &|| false)?;
            assert_eq!(fs::read(piece(&retry, 0))?, &prefix[5..]);
        }
        assert!(completed);
        Ok(())
    }

    #[test]
    fn refuses_existing_files_and_excess_bytes_before_truncation() -> Result<()> {
        let (dir, mut legacy) = setup(&[0; 32])?;
        let parts = dir.path().join("parts");
        let run =
            |file: &mut File, size| convert::<8>(file, &parts, &[entry(Some(size))], 5, &|| false);
        assert!(run(&mut legacy, 26).is_err());
        let existing = piece(&parts, 0);
        fs::write(&existing, b"conserver")?;
        assert!(run(&mut legacy, 27).is_err());
        assert_eq!(fs::read(existing)?, b"conserver");
        assert_eq!(legacy.metadata()?.len(), 32);
        Ok(())
    }
}
