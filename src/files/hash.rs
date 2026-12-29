//! Lecture et empreinte communes aux fichiers et aux dossiers.
use super::BLOCK;
use anyhow::{Context, Result, ensure};
use std::{fs::File, io::Read, thread};
use tokio::sync::Semaphore;

pub(crate) const PARALLEL_FROM: u64 = 16 * 1024 * 1024;
// Lecteurs et hacheurs auxiliaires, tous fichiers et transferts confondus.
// En cas de saturation le thread appelant continue seul, sans attente.
pub(crate) static HELPERS: Semaphore = Semaphore::const_new(4);

/// Lit le fichier depuis sa position initiale, sous le verrou de l’appelant.
/// Si le contenu tient dans le tampon, il y reste intégralement disponible.
pub(crate) fn digest(
    file: &mut File,
    size: u64,
    scratch: &mut [u8],
    progress: impl FnMut(u64) -> Result<()>,
) -> Result<String> {
    let hash = hash_blocks(file, size, scratch, progress)?;
    ensure!(
        file.metadata()?.len() == size,
        "Le fichier a changé pendant sa lecture."
    );
    Ok(hash.to_hex().to_string())
}

pub(crate) fn hash_blocks(
    file: &mut File,
    size: u64,
    scratch: &mut [u8],
    mut progress: impl FnMut(u64) -> Result<()>,
) -> Result<blake3::Hash> {
    ensure!(size == 0 || !scratch.is_empty(), "Tampon de lecture vide.");
    let hash = if size >= PARALLEL_FROM
        && size > scratch.len() as u64
        && let Ok(_permit) = HELPERS.try_acquire()
    {
        // Pendant le hachage du bloc précédent, lire le suivant. Au plus un
        // bloc attend son tour. Les trois tampons ne servent qu’à cet appel.
        thread::scope(|scope| -> Result<_> {
            use std::sync::mpsc::sync_channel;
            let (send, items) = sync_channel::<(Vec<u8>, usize)>(1);
            let (pool, spares) = sync_channel(3);
            for _ in 0..3 {
                pool.send(vec![0; 2 * BLOCK])
                    .context("Préparation interrompue.")?;
            }
            let worker = thread::Builder::new().spawn_scoped(scope, move || {
                let mut hash = blake3::Hasher::new();
                for (bytes, n) in items {
                    hash.update(&bytes[..n]);
                    if pool.send(bytes).is_err() {
                        break;
                    }
                }
                hash
            })?;
            let mut done = 0;
            while done < size {
                let mut buffer = spares.recv().context("Vérification interrompue.")?;
                let n = (size - done).min(buffer.len() as u64) as usize;
                file.read_exact(&mut buffer[..n])?;
                send.send((buffer, n))
                    .context("Vérification interrompue.")?;
                done += n as u64;
                progress(done)?;
            }
            drop(send);
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("Vérification interrompue."))
        })?
    } else {
        let mut hash = blake3::Hasher::new();
        let mut done = 0;
        while done < size {
            let n = (size - done).min(scratch.len() as u64) as usize;
            file.read_exact(&mut scratch[..n])?;
            hash.update(&scratch[..n]);
            done += n as u64;
            progress(done)?;
        }
        hash
    };
    Ok(hash.finalize())
}
