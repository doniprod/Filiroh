//! Lecture des dossiers hors du runtime asynchrone. Aucun instantané sur disque.
//! Les noms et les empreintes des fichiers déterminent le manifeste proposé.
use super::{Entry, MAX_DEPTH, MAX_ENTRIES, MAX_HEADER, manifest};
use crate::{
    archives::{Kind, guard_source, open_checked, open_entry},
    files::{
        self, Meta,
        hash::{HELPERS, digest},
    },
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{
    io::AsyncWrite,
    sync::{mpsc, watch},
    task::spawn_blocking,
};

const BLOCK: usize = files::BLOCK;
const MAX_OPEN: usize = if cfg!(target_os = "android") { 32 } else { 256 };
const MAX_CACHED_FILE: usize = 16 * 1024;
const MAX_CACHED_BYTES: usize = 4 * 1024 * 1024;
const MAX_CACHED_ITEMS: usize = 4096;
const _: () = assert!(MAX_CACHED_FILE <= BLOCK);

// Réservé à la vérification d'un seul envoi, jamais à la préparation de
// l'offre. L'empreinte désigne les octets déjà lus, pas un chemin à rouvrir.
#[derive(Default)]
struct Verified {
    contents: HashMap<String, Range<usize>>,
    bytes: Vec<u8>,
}

impl Verified {
    fn get(&self, hash: &str) -> Option<&[u8]> {
        self.contents
            .get(hash)
            .map(|range| &self.bytes[range.clone()])
    }

    fn remember(&mut self, hash: &str, size: u64, scratch: &[u8], remaining: u64) -> bool {
        if size == 0 || size > MAX_CACHED_FILE as u64 {
            return false;
        }
        if self.contents.contains_key(hash) {
            return true;
        }
        let start = self.bytes.len();
        let next = start + size as usize;
        let limit = remaining.min(MAX_CACHED_BYTES as u64) as usize;
        if self.contents.len() >= MAX_CACHED_ITEMS || next > limit {
            return false;
        }
        // Un seul tampon pour tous les petits fichiers. Grandir par paliers
        // sans réserver tout le budget pour une petite offre ou une reprise.
        if next > self.bytes.capacity() {
            let capacity = next.next_power_of_two().min(limit);
            if self.bytes.try_reserve_exact(capacity - start).is_err() {
                return false;
            }
        }
        // digest laisse intégralement dans scratch un fichier de cette taille.
        self.bytes.extend_from_slice(&scratch[..size as usize]);
        self.contents.insert(hash.to_owned(), start..next);
        true
    }
}

enum Work {
    Prepare(watch::Sender<u64>),
    Send {
        target: Meta,
        offset: u64,
        output: mpsc::Sender<Vec<u8>>,
    },
}

impl Work {
    fn check(&self) -> Result<()> {
        let closed = match self {
            Self::Prepare(progress) => progress.is_closed(),
            Self::Send { output, .. } => output.is_closed(),
        };
        ensure!(!closed, "Préparation du dossier annulée.");
        Ok(())
    }
}

struct Scan {
    entries: Vec<Entry>,
    verified: Verified,
    held: BTreeMap<(u64, String), File>,
    names: usize,
    count: usize,
    pool: Option<mpsc::Receiver<Vec<u8>>>,
    bytes: u64,
    scratch: Vec<u8>,
    last_progress: Instant,
}

fn name(path: &Path) -> Result<&str> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("Nom de fichier non valide.")?;
    files::check_name(name)
        .with_context(|| format!("Nom non pris en charge dans « {} ».", path.display()))?;
    Ok(name)
}

struct Reader<'a, 'b> {
    scan: &'a Mutex<&'b mut Scan>,
    stopped: &'a AtomicBool,
    work: &'a Work,
    scratch: Vec<u8>,
}

impl Reader<'_, '_> {
    fn visit(
        &mut self,
        dir: &Path,
        prefix: &str,
        depth: usize,
        children: &mut dyn Iterator<Item = std::io::Result<fs::DirEntry>>,
    ) -> Result<()> {
        for item in children {
            if self.stopped.load(Ordering::Relaxed) {
                return Ok(());
            }
            self.work.check()?;
            ensure!(
                depth <= MAX_DEPTH,
                "Le dossier dépasse {MAX_DEPTH} niveaux."
            );
            let item = item.with_context(|| {
                format!("Impossible de lire un élément de « {} ».", dir.display())
            })?;
            let path = item.path();
            let relative = format!("{prefix}{}", name(&path)?);
            {
                let mut scan = self.scan.lock().unwrap();
                scan.count += 1;
                ensure!(
                    scan.count <= MAX_ENTRIES,
                    "Le dossier dépasse {MAX_ENTRIES} éléments."
                );
                scan.names += relative.len();
                ensure!(
                    scan.names <= MAX_HEADER,
                    "La liste des chemins du dossier est trop longue."
                );
            }
            let info = item
                .metadata()
                .with_context(|| format!("Impossible de lire « {} ».", path.display()))?;
            let kind = if info.is_dir() {
                Kind::Directory
            } else {
                Kind::File
            };
            let (mut file, size) = open_entry(&path, kind, &info)?;
            if info.is_dir() {
                let prefix = format!("{relative}/");
                self.scan.lock().unwrap().entries.push(Entry {
                    path: relative,
                    size: None,
                    hash: String::new(),
                });
                let mut children = fs::read_dir(&path)
                    .with_context(|| format!("Impossible de parcourir « {} ».", path.display()))?;
                self.visit(&path, &prefix, depth + 1, &mut children)?;
                drop(file);
                continue;
            }
            let capacity = size.min(BLOCK as u64) as usize;
            if capacity > self.scratch.len() {
                self.scratch.resize(capacity.next_power_of_two(), 0);
            }
            let mut last = 0;
            let hash = digest(&mut file, size, &mut self.scratch, |n| {
                self.work.check()?;
                ensure!(
                    !self.stopped.load(Ordering::Relaxed),
                    "Lecture du dossier interrompue."
                );
                if let Work::Prepare(progress) = self.work {
                    let mut scan = self.scan.lock().unwrap();
                    scan.bytes = scan
                        .bytes
                        .checked_add(n - last)
                        .context("Dossier trop volumineux.")?;
                    last = n;
                    if scan.last_progress.elapsed() >= Duration::from_millis(100) {
                        progress.send_replace(scan.bytes);
                        scan.last_progress = Instant::now();
                    }
                }
                Ok(())
            })
            .with_context(|| format!("Lecture interrompue pour « {} ».", path.display()))?;
            let mut scan = self.scan.lock().unwrap();
            // Garder en priorité les descripteurs des gros fichiers. Tout
            // fichier sans copie vérifiée ni descripteur sera contrôlé à nouveau.
            if let Work::Send { target, offset, .. } = self.work
                && size > 0
                && !scan.verified.remember(
                    &hash,
                    size,
                    &self.scratch,
                    target.size.saturating_sub(*offset),
                )
                && (scan.held.len() < MAX_OPEN
                    || scan.held.keys().next().is_some_and(|k| k.0 < size))
            {
                if scan.held.len() == MAX_OPEN {
                    scan.held.pop_first();
                }
                scan.held.insert((size, relative.clone()), file);
            }
            scan.entries.push(Entry {
                path: relative,
                size: Some(size),
                hash,
            });
        }
        Ok(())
    }
}
impl Scan {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            verified: Verified::default(),
            held: BTreeMap::new(),
            names: 0,
            count: 0,
            pool: None,
            bytes: 0,
            scratch: Vec::new(),
            last_progress: Instant::now(),
        }
    }

    fn walk(&mut self, dir: &Path, prefix: &str, depth: usize, work: &Work) -> Result<()> {
        // Les deux lecteurs se répartissent les entrées de la racine.
        // Chacun garde ses propres ancêtres verrouillés lors de la descente.
        // Le tri final rend le manifeste indépendant de leur ordre d’arrivée.
        let children = Mutex::new(
            fs::read_dir(dir)
                .with_context(|| format!("Impossible de parcourir « {} ».", dir.display()))?,
        );
        let scan = Mutex::new(self);
        let stopped = AtomicBool::new(false);
        let read = || {
            let mut reader = Reader {
                work,
                scan: &scan,
                stopped: &stopped,
                scratch: Vec::new(),
            };
            let mut items = std::iter::from_fn(|| children.lock().unwrap().next());
            if let Err(e) = reader.visit(dir, prefix, depth, &mut items) {
                stopped.store(true, Ordering::Relaxed);
                return Err(e);
            }
            Ok(reader.scratch)
        };
        thread::scope(|scope| -> Result<()> {
            let other = HELPERS.try_acquire().ok().and_then(|permit| {
                thread::Builder::new()
                    .spawn_scoped(scope, move || {
                        let _permit = permit;
                        read()
                    })
                    .ok()
            });
            let mut scratch = read()?;
            if let Some(other) = other {
                let second = other
                    .join()
                    .map_err(|_| anyhow::anyhow!("Lecture interrompue."))??;
                // La seconde vérification peut concerner un fichier de l’un
                // ou l’autre lecteur. Garder leur plus grand tampon.
                if second.len() > scratch.len() {
                    scratch = second;
                }
            }
            scan.lock().unwrap().scratch = scratch;
            Ok(())
        })
    }

    fn run(root: PathBuf, work: Work) -> Result<Meta> {
        Self::run_with_pool(root, work, None)
    }

    fn run_with_pool(
        root: PathBuf,
        work: Work,
        pool: Option<mpsc::Receiver<Vec<u8>>>,
    ) -> Result<Meta> {
        work.check()?;
        let _parents = guard_source(&root)?;
        let _root = open_checked(&root, Kind::Directory)?;
        let name = name(&root)?.to_owned();
        let mut scan = Self::new();
        scan.pool = pool;
        scan.walk(&root, "", 1, &work)?;
        work.check()?;
        // Le préfixe d’un enfant contient le chemin complet de son parent.
        scan.entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        let (header, size, hash) = manifest(&scan.entries)?;
        let meta = Meta { name, size, hash };
        if let Work::Send {
            target,
            offset,
            output,
        } = work
        {
            ensure!(
                meta.name == target.name && meta.size == target.size && meta.hash == target.hash,
                "Le dossier a changé depuis la proposition. Proposez-le à nouveau."
            );
            let skip = offset.saturating_sub(header.len() as u64);
            // Le premier élément du canal est toujours le manifeste approuvé.
            output.blocking_send(header).context("Envoi interrompu.")?;
            scan.stream(&root, skip, &output)?;
        }
        Ok(meta)
    }

    fn stream(mut self, root: &Path, mut skip: u64, output: &mpsc::Sender<Vec<u8>>) -> Result<()> {
        let mut held: HashMap<_, _> = self
            .held
            .into_iter()
            .map(|((_, name), f)| (name, f))
            .collect();
        let mut active_dir = "";
        let mut dir = root.to_owned();
        let mut guards = Vec::new();
        let mut block = Vec::with_capacity(BLOCK);
        for entry in &self.entries {
            ensure!(!output.is_closed(), "Envoi interrompu.");
            let Some(size) = entry.size else { continue };
            if skip >= size {
                skip -= size;
                held.remove(&entry.path);
                continue;
            }
            if let Some(bytes) = self.verified.get(&entry.hash) {
                ensure!(
                    bytes.len() as u64 == size,
                    "Taille des octets vérifiés incorrecte."
                );
                enqueue(output, &mut block, &bytes[skip as usize..])?;
                skip = 0;
                continue;
            }
            let mut file = if let Some(file) = held.remove(&entry.path) {
                file
            } else {
                // Rouvrir chaque composant sans suivre de lien. Garder la chaîne
                // ouverte pour les fichiers voisins du même répertoire.
                let (parent, leaf) = entry.path.rsplit_once('/').unwrap_or(("", &entry.path));
                if parent != active_dir {
                    guards.clear();
                    dir = root.to_owned();
                    for part in parent.split('/').filter(|s| !s.is_empty()) {
                        dir.push(part);
                        guards.push(open_checked(&dir, Kind::Directory)?);
                    }
                    active_dir = parent;
                }
                let mut file = open_checked(&dir.join(leaf), Kind::File)?;
                ensure!(
                    file.metadata()?.len() == size,
                    "Taille du fichier modifiée."
                );
                let hash = digest(&mut file, size, &mut self.scratch, |_| {
                    ensure!(!output.is_closed(), "Envoi interrompu.");
                    Ok(())
                })?;
                ensure!(
                    hash == entry.hash,
                    "Le fichier a changé depuis la proposition."
                );
                if size <= BLOCK as u64 {
                    // L’intégralité du fichier vient d’être vérifiée dans ce tampon.
                    enqueue(
                        output,
                        &mut block,
                        &self.scratch[skip as usize..size as usize],
                    )?;
                    skip = 0;
                    continue;
                }
                file
            };
            file.seek(SeekFrom::Start(skip))?;
            let mut remaining = size - skip;
            skip = 0;

            if remaining >= BLOCK as u64 && !block.is_empty() {
                output
                    .blocking_send(std::mem::take(&mut block))
                    .context("Envoi interrompu.")?;
            }
            // Un bloc complet va directement du descripteur au canal. Le
            // consommateur rend son tampon après la dernière écriture réseau.
            while remaining >= BLOCK as u64 {
                let mut bytes = self
                    .pool
                    .as_mut()
                    .and_then(|pool| pool.try_recv().ok())
                    .unwrap_or_else(|| vec![0; BLOCK]);
                file.read_exact(&mut bytes)?;
                output.blocking_send(bytes).context("Envoi interrompu.")?;
                remaining -= BLOCK as u64;
            }
            if remaining != 0 {
                let n = remaining as usize;
                file.read_exact(&mut self.scratch[..n])?;
                enqueue(output, &mut block, &self.scratch[..n])?;
            }
        }
        if !block.is_empty() {
            output.blocking_send(block).context("Envoi interrompu.")?;
        }
        Ok(())
    }
}

// Agréger les petits fichiers. Le canal contient au plus deux blocs en attente
// et sa fermeture débloque instantanément le producteur lors d’une annulation.
fn enqueue(output: &mpsc::Sender<Vec<u8>>, block: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    if block.len() + bytes.len() > BLOCK {
        let full = std::mem::replace(block, Vec::with_capacity(BLOCK));
        output.blocking_send(full).context("Envoi interrompu.")?;
    }
    block.extend_from_slice(bytes);
    Ok(())
}

pub(crate) async fn prepare(path: &Path, progress: impl Fn(u64)) -> Result<Meta> {
    let root = path.to_owned();
    let (progress_tx, mut rx) = watch::channel(0);
    let worker = spawn_blocking(move || Scan::run(root, Work::Prepare(progress_tx)));
    progress(0);
    while rx.changed().await.is_ok() {
        progress(*rx.borrow_and_update());
    }
    let meta = worker.await??;
    progress(meta.size);
    Ok(meta)
}

pub(crate) async fn serve(
    path: &Path,
    meta: &Meta,
    offset: u64,
    tx: &mut (impl AsyncWrite + Unpin),
    progress: impl Fn(u64),
) -> Result<()> {
    ensure!(offset <= meta.size, "Position de reprise incorrecte.");
    let root = path.to_owned();
    let target = meta.clone();
    files::send_blocks(meta.size, offset, tx, progress, move |output, spares| {
        Scan::run_with_pool(
            root,
            Work::Send {
                target,
                offset,
                output,
            },
            Some(spares),
        )
        .map(|_| ())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;
    use tempfile::tempdir;
    use tokio::time::timeout;

    fn file(path: &str, data: &[u8]) -> Entry {
        Entry {
            path: path.into(),
            size: Some(data.len() as u64),
            hash: blake3::hash(data).to_hex().to_string(),
        }
    }
    fn folder(path: &str) -> Entry {
        Entry {
            path: path.into(),
            size: None,
            hash: String::new(),
        }
    }

    #[tokio::test]
    async fn stable_order_and_resumption_across_header_and_content_boundaries() -> Result<()> {
        let dir = tempdir()?;
        let root = dir.path().join("Été");
        fs::create_dir_all(root.join("Photos/Vide"))?;
        let bytes = vec![47; BLOCK + 11];
        fs::write(root.join("fin.bin"), &bytes)?;
        fs::write(root.join("Photos/東京.txt"), b"debut")?;
        fs::write(root.join("Photos/zero.txt"), b"")?;
        let entries = [
            folder("Photos"),
            folder("Photos/Vide"),
            file("Photos/zero.txt", b""),
            file("Photos/東京.txt", b"debut"),
            file("fin.bin", &bytes),
        ];
        let (mut expected, size, hash) = manifest(&entries)?;
        let prefix = expected.len() as u64;
        expected.extend_from_slice(b"debut");
        expected.extend_from_slice(&bytes);
        let meta = prepare(&root, |_| {}).await?;
        assert_eq!(meta.name, "Été");
        assert_eq!(meta.hash, hash);
        assert_eq!(meta.size, size);
        assert_eq!(size, expected.len() as u64);
        for offset in [
            0,
            1,
            prefix - 1,
            prefix,
            prefix + 3,
            prefix + 5,
            prefix + 7,
            size - 1,
            size,
        ] {
            let mut out = Vec::new();
            let positions = std::cell::RefCell::new(Vec::new());
            serve(&root, &meta, offset, &mut out, |n| {
                positions.borrow_mut().push(n)
            })
            .await?;
            assert_eq!(out[0], 1);
            assert_eq!(&out[1..], &expected[offset as usize..]);
            assert_eq!(positions.borrow().first(), Some(&offset));
            assert_eq!(positions.borrow().last(), Some(&size));
        }
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn empty_root_and_refusal_of_changes_before_serving() -> Result<()> {
        let dir = tempdir()?;
        let root = dir.path().join("Test");
        fs::create_dir(&root)?;
        let empty = prepare(&root, |_| {}).await?;
        let (header, size, hash) = manifest(&[])?;
        assert_eq!(empty.size, size);
        assert_eq!(empty.hash, hash);
        let mut bytes = vec![];
        serve(&root, &empty, 0, &mut bytes, |_| {}).await?;
        assert_eq!(&bytes[1..], header);
        let item = root.join("note.txt");
        fs::write(&item, b"public")?;
        let before = prepare(&root, |_| {}).await?;
        fs::write(&item, b"prive!")?;
        for stale in [empty, before] {
            let mut out = vec![];
            assert!(serve(&root, &stale, 0, &mut out, |_| {}).await.is_err());
            assert_eq!(out, [2]);
        }
        #[cfg(windows)]
        fs::hard_link(&item, dir.path().join("ailleurs.txt"))?;
        #[cfg(target_os = "android")]
        std::os::unix::fs::symlink(&item, root.join("ailleurs.txt"))?;
        assert!(prepare(&root, |_| {}).await.is_err());
        Ok(())
    }

    #[test]
    fn verified_content_respects_byte_entry_and_resume_limits() {
        let data = [42; MAX_CACHED_FILE];
        let mut cache = Verified::default();
        assert!(!cache.remember("large", MAX_CACHED_FILE as u64 + 1, &data, u64::MAX));
        assert!(!cache.remember("resume", 4, &data, 3));
        assert!(cache.contents.is_empty());
        for i in 0..MAX_CACHED_BYTES / MAX_CACHED_FILE {
            assert!(cache.remember(&i.to_string(), data.len() as u64, &data, u64::MAX));
        }
        assert!(cache.remember("0", data.len() as u64, &data, u64::MAX));
        assert_eq!(cache.bytes.len(), MAX_CACHED_BYTES);
        assert!(!cache.remember("overflow", 1, &data, u64::MAX));

        let mut cache = Verified::default();
        for i in 0..MAX_CACHED_ITEMS {
            assert!(cache.remember(&i.to_string(), 1, &data, u64::MAX));
        }
        assert_eq!(cache.bytes.len(), MAX_CACHED_ITEMS);
        assert_eq!(cache.get("0").unwrap(), &[42]);
        assert!(!cache.remember("overflow", 1, &data, u64::MAX));
    }

    #[test]
    fn resumed_stream_reads_thousands_of_verified_files_in_manifest_order() -> Result<()> {
        let root = tempdir()?;
        let mut scan = Scan::new();
        let mut expected = Vec::new();
        let skip = 37;
        // Le dernier fichier est un doublon du premier. Les lecteurs ont
        // vérifié les fichiers dans l'ordre inverse de celui du manifeste.
        let remaining = 2049 * 1024 - skip;
        for i in (0..=2048u32).rev() {
            let data = (i % 2048).to_le_bytes().repeat(256);
            let entry = file(&format!("{i:04}"), &data);
            assert!(scan.verified.remember(&entry.hash, 1024, &data, remaining));
            scan.entries.push(entry);
        }
        assert_eq!(scan.verified.contents.len(), 2048);
        assert_eq!(scan.verified.bytes.len(), 2048 * 1024);
        scan.entries.reverse();
        for i in 0..=2048u32 {
            expected.extend((i % 2048).to_le_bytes().repeat(256));
        }
        // Le dossier est vide. Toute tentative de réouverture échouerait.
        let (output, mut rx) = mpsc::channel(expected.len().div_ceil(BLOCK) + 1);
        scan.stream(root.path(), skip, &output)?;
        let mut received = Vec::new();
        while let Ok(block) = rx.try_recv() {
            received.extend(block);
        }
        assert!(received == expected[skip as usize..]);
        Ok(())
    }

    #[test]
    fn replacing_cached_files_after_verification_cannot_change_sent_bytes() -> Result<()> {
        let home = tempdir()?;
        let root = home.path().join("Dossier");
        fs::create_dir(&root)?;
        let original = [("a", "public"), ("b", "suite"), ("c", "public")];
        let entries = original.map(|(path, bytes)| file(path, bytes.as_bytes()));
        for (name, data) in original {
            fs::write(root.join(name), data)?;
        }
        let (header, size, hash) = manifest(&entries)?;
        let (output, mut rx) = mpsc::channel(2);
        let work = Work::Send {
            target: Meta {
                name: "Dossier".into(),
                size,
                hash: hash.clone(),
            },
            offset: header.len() as u64 + 2,
            output: output.clone(),
        };
        let mut scan = Scan::new();
        scan.walk(&root, "", 1, &work)?;
        scan.entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(manifest(&scan.entries)?.2, hash);
        assert_eq!(scan.verified.contents.len(), 2);
        assert_eq!(scan.verified.bytes.len(), 11);
        assert!(scan.held.is_empty());

        // Après la validation, remplacer une source, en modifier une autre
        // à taille identique et supprimer la troisième. Aucune réouverture.
        fs::rename(root.join("a"), home.path().join("original"))?;
        fs::write(root.join("a"), "secret")?;
        fs::write(root.join("b"), "autre")?;
        fs::remove_file(root.join("c"))?;
        scan.stream(&root, 2, &output)?;
        assert_eq!(rx.try_recv()?, b"blicsuitepublic");
        assert!(rx.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn retained_handles_and_reopened_files_both_reject_late_edits() -> Result<()> {
        let dir = tempdir()?;
        let root = dir.path();
        for i in 0..MAX_OPEN + 2 {
            fs::write(root.join(format!("{i}.txt")), b"A")?;
        }
        let mut scan = Scan::new();
        let (output, mut rx) = mpsc::channel(2);
        let work = Work::Send {
            target: Meta {
                name: "exemple".into(),
                size: 0,
                hash: String::new(),
            },
            offset: 0,
            output: output.clone(),
        };
        scan.walk(root, "", 1, &work)?;
        assert_eq!(scan.held.len(), MAX_OPEN);
        #[cfg(windows)]
        {
            let (_, path) = scan.held.keys().next().unwrap();
            assert!(fs::write(root.join(path), b"B").is_err());
        }
        let unheld = scan
            .entries
            .iter()
            .find(|e| !scan.held.contains_key(&(1, e.path.clone())))
            .unwrap();
        fs::write(root.join(&unheld.path), b"B")?;
        assert!(scan.stream(root, 0, &output).is_err());
        assert!(rx.try_recv().is_err());
        Ok(())
    }

    #[tokio::test]
    async fn closing_the_consumer_releases_a_blocked_producer() -> Result<()> {
        let dir = tempdir()?;
        let root = dir.path().to_owned();
        let path = root.join("grand.bin");
        fs::write(&path, vec![42; BLOCK * 5])?;
        let target = prepare(&root, |_| {}).await?;
        let (output, mut rx) = mpsc::channel(1);
        let worker = spawn_blocking(move || {
            Scan::run(
                root,
                Work::Send {
                    target,
                    offset: 0,
                    output,
                },
            )
        });
        assert!(rx.recv().await.is_some());
        drop(rx);
        assert!(timeout(Duration::from_secs(3), worker).await??.is_err());
        fs::write(path, b"libre")?;
        Ok(())
    }

    #[test]
    fn digest_retains_small_inputs_and_stops_on_cancellation() -> Result<()> {
        use std::io::Write;
        let mut file = tempfile::tempfile()?;
        let empty = digest(&mut file, 0, &mut [], |_| Ok(()))?;
        assert_eq!(empty, blake3::hash(&[]).to_hex().as_str());
        let mut expected = blake3::Hasher::new();
        let mut chunk = vec![0; BLOCK];
        for i in 0..files::hash::PARALLEL_FROM / BLOCK as u64 {
            chunk.fill(i as u8);
            file.write_all(&chunk)?;
            expected.update(&chunk);
        }
        file.write_all(b"fin")?;
        expected.update(b"fin");
        let size = file.metadata()?.len();
        file.rewind()?;
        let mut last = 0;
        let full = digest(&mut file, size, &mut chunk, |n| {
            assert!(n > last && n <= size);
            last = n;
            Ok(())
        })?;
        assert_eq!(last, size);
        assert_eq!(full, expected.finalize().to_hex().as_str());
        file.rewind()?;
        let error = digest(&mut file, size, &mut chunk, |_| bail!("annulé")).unwrap_err();
        assert_eq!(error.to_string(), "annulé");
        assert!(file.stream_position()? < size);
        file.set_len(3)?;
        file.rewind()?;
        file.write_all(b"abc")?;
        file.rewind()?;
        assert!(digest(&mut file, 3, &mut [], |_| Ok(())).is_err());
        let small = digest(&mut file, 3, &mut chunk, |_| Ok(()))?;
        assert_eq!(&chunk[..3], b"abc");
        assert_eq!(small, blake3::hash(b"abc").to_hex().as_str());
        Ok(())
    }

    #[tokio::test]
    async fn recycled_blocks_preserve_partial_boundaries_and_resumption() -> Result<()> {
        let dir = tempdir()?;
        let root = dir.path();
        let a: Vec<_> = (0..5 * BLOCK + 37).map(|i| (i % 251) as u8).collect();
        let b = vec![77; 4 * BLOCK + 91];
        fs::write(root.join("a"), &a)?;
        fs::write(root.join("b"), &b)?;
        let (mut expected, size, _) = manifest(&[file("a", &a), file("b", &b)])?;
        let prefix = expected.len() as u64;
        expected.extend_from_slice(&a);
        expected.extend_from_slice(&b);
        let meta = prepare(root, |_| {}).await?;
        for offset in [0, prefix + BLOCK as u64 + 13, size - BLOCK as u64] {
            let mut out = Vec::new();
            serve(root, &meta, offset, &mut out, |_| {}).await?;
            assert_eq!(out[0], 1);
            assert!(out[1..] == expected[offset as usize..]);
        }
        Ok(())
    }
}
