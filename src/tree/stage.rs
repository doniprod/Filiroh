//! Le fichier .part ne contient que l'index. Le dossier voisin contient
//! une pièce par fichier non vide. Les pièces ne sont jamais concaténées.
//! Une fois vérifiées, elles sont renommées sur le même volume.
use super::{Entry, Meta, files, piece, read_index, rename_new};
use crate::archives::{self, Kind, open_checked};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const MAGIC: &[u8; 8] = b"FILITR01";
// Magic, empreinte de l'index, taille totale, position indicative pour l'UI.
const POSITION: u64 = 48;
const MAX_HELD: usize = if cfg!(target_os = "android") { 32 } else { 512 };
const MAX_HELD_SIZE: u64 = 32 * 1024 * 1024;

fn marker(meta: &Meta) -> Result<[u8; 48]> {
    let mut tag = [0; 48];
    tag[..8].copy_from_slice(MAGIC);
    let digest = blake3::Hash::from_hex(
        meta.hash
            .strip_prefix(super::PREFIX)
            .context("Dossier attendu.")?,
    )?;
    tag[8..40].copy_from_slice(digest.as_bytes());
    tag[40..].copy_from_slice(&meta.size.to_be_bytes());
    Ok(tag)
}

pub(crate) fn partial_size(part: &Path) -> Option<u64> {
    let root = part.with_extension("tree.part");
    files::check_directory(&root).ok()?;
    let path = root.join("state");
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || files::is_link(&info) {
        return None;
    }
    let mut state = [0; 56];
    #[cfg(windows)]
    let mut file = File::open(path).ok()?;
    #[cfg(target_os = "android")]
    let mut file = archives::open_entry(&path, Kind::File, &info).ok()?.0;
    file.read_exact(&mut state).ok()?;
    if &state[..8] != MAGIC {
        return None;
    }
    let size = u64::from_be_bytes(state[40..48].try_into().ok()?);
    let pos = u64::from_be_bytes(state[48..].try_into().ok()?);
    (pos <= size).then_some(pos)
}

fn locked(path: &Path, create: bool) -> io::Result<File> {
    let mut opts = File::options();
    opts.read(true).write(true).create(create);
    files::platform::configure(&mut opts, true);
    opts.open(path)
}

fn exclusive(path: &Path, create: bool) -> Result<File> {
    let file = locked(path, create)?;
    #[cfg(windows)]
    {
        let m = file.metadata()?;
        ensure!(
            m.is_file() && !files::is_link(&m),
            "Fichier temporaire non autorisé."
        );
    }
    files::platform::protect(&file, path)?;
    Ok(file)
}

pub(super) struct Stage {
    held: Vec<(usize, File)>,
    held_size: u64,
    pub parts: PathBuf,
    root: PathBuf,
    _root: File,
    _parts: File,
    state: File,
    #[cfg(windows)]
    mark: bool,
}

impl Stage {
    pub fn open(part: &Path, meta: &Meta) -> Result<Self> {
        let root = part.with_extension("tree.part");
        let new = match fs::create_dir(&root) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
            Err(e) => return Err(e.into()),
        };
        let root_guard = open_checked(&root, Kind::Ancestor)?;
        #[cfg(windows)]
        let mark = files::platform::named_streams(&root_guard)?;
        let state_path = root.join("state");
        let tag = marker(meta)?;
        let mut state = if new {
            let mut opts = File::options();
            files::platform::configure(&mut opts, true);
            let mut f = opts.create_new(true).write(true).open(&state_path)?;
            f.write_all(&tag)?;
            f.write_all(&0u64.to_be_bytes())?;
            f.sync_all()?;
            f
        } else {
            let mut f = exclusive(&state_path, false)?;
            let mut saved = [0; 48];
            f.read_exact(&mut saved)?;
            ensure!(
                saved == tag,
                "Ce dossier de reprise appartient à un autre transfert."
            );
            f
        };
        state.seek(SeekFrom::Start(POSITION))?;
        let parts = root.join("parts");
        if !parts.try_exists()? {
            fs::create_dir(&parts)?;
        }
        // FileRenameInfo ouvre le répertoire cible en écriture. Les verrous
        // d'ancêtre empêchent sa substitution tout en permettant les renommages.
        let parts_guard = open_checked(&parts, Kind::Ancestor)?;
        Ok(Self {
            root,
            parts,
            state,
            #[cfg(windows)]
            mark,
            held: Vec::new(),
            held_size: 0,
            _root: root_guard,
            _parts: parts_guard,
        })
    }

    pub fn checkpoint(&mut self, position: u64) -> Result<()> {
        self.state.seek(SeekFrom::Start(POSITION))?;
        self.state.write_all(&position.to_be_bytes())?;
        Ok(())
    }

    // L'autorité pour la reprise est la longueur réelle des pièces, même
    // après une coupure avant l'écriture du dernier point de progression.
    pub fn prefix(&self, entries: &[Entry]) -> Result<u64> {
        let mut lengths = vec![0; entries.len()];
        for item in fs::read_dir(&self.parts)? {
            let item = item?;
            let index = piece_index(&item.path(), entries)?;
            let m = item.metadata()?;
            ensure!(
                m.is_file() && !files::is_link(&m) && m.len() <= entries[index].size.unwrap(),
                "Pièce de reprise invalide."
            );
            lengths[index] = m.len();
        }
        let mut total = 0;
        for (entry, len) in entries.iter().zip(lengths) {
            total += len;
            if entry.size.is_some_and(|s| len < s) {
                break;
            }
        }
        Ok(total)
    }

    fn create(&self, path: &Path) -> Result<File> {
        let mut options = File::options();
        files::platform::configure(&mut options, true);
        let file = options.write(true).create_new(true).open(path)?;
        #[cfg(target_os = "android")]
        files::platform::lock(&file)?;
        #[cfg(windows)]
        if self.mark {
            files::platform::mark_internet(path)?;
        }
        Ok(file)
    }

    fn reopen(&self, path: &Path) -> Result<(File, u64)> {
        let file = locked(path, false)?;
        #[cfg(target_os = "android")]
        files::platform::lock(&file)?;
        let size = piece_size(&file)?;
        // Les pièces sont toutes sur le volume du dossier de travail.
        #[cfg(windows)]
        if self.mark {
            files::platform::mark_internet(path)?;
        }
        Ok((file, size))
    }

    pub fn writer(&self, index: usize, offset: u64) -> Result<File> {
        let path = piece(&self.parts, index);
        if offset == 0 {
            match self.create(&path) {
                Err(e)
                    if e.downcast_ref::<io::Error>()
                        .is_some_and(|e| e.kind() == io::ErrorKind::AlreadyExists) => {}
                result => return result,
            }
        }
        let (mut file, len) = self.reopen(&path)?;
        ensure!(offset <= len, "La pièce de reprise a changé.");
        if len != offset {
            file.set_len(offset)?;
        }
        file.seek(SeekFrom::Start(offset))?;
        Ok(file)
    }

    pub fn completed(&mut self, index: usize, size: u64, file: File) {
        // Garder les petits fichiers verrouillés évite une réouverture et
        // un second marquage. Fermer aussitôt les gros pour libérer les
        // réservations temporaires de NTFS avant de démarrer le suivant.
        if size <= 1024 * 1024
            && self.held.len() < MAX_HELD
            && self.held_size + size <= MAX_HELD_SIZE
            // NTFS peut réserver presque le double tant qu'une pièce est
            // ouverte. En cas de refus, la fermeture rend l'espace en trop.
            && files::platform::allocate(&file, size).is_ok()
        {
            self.held_size += size;
            self.held.push((index, file));
        }
    }

    fn ready(&self) -> PathBuf {
        self.root.join("ready")
    }

    // Un arrêt pendant le classement ne perd pas les pièces déjà vérifiées.
    // Ne jamais suivre de lien ni effacer récursivement un répertoire retrouvé.
    pub fn recover(&self, entries: &[Entry]) -> Result<()> {
        let root = self.ready();
        if !root.try_exists()? {
            return Ok(());
        }
        let guard = open_checked(&root, Kind::Directory)?;
        for (i, e) in entries.iter().enumerate().rev() {
            let path = root.join(&e.path);
            if !path.try_exists()? {
                continue;
            }
            let _ancestors = archives::guard_parents(&path)?;
            match e.size {
                None => {
                    drop(open_checked(&path, Kind::Directory)?);
                    fs::remove_dir(&path)?;
                }
                Some(0) => {
                    let f = open_checked(&path, Kind::File)?;
                    ensure!(f.metadata()?.len() == 0, "Un fichier de travail a changé.");
                    drop(f);
                    fs::remove_file(&path)?;
                }
                Some(_) => {
                    let f = exclusive(&path, false)?;
                    let part = piece(&self.parts, i);
                    #[cfg(target_os = "android")]
                    if part.try_exists()? {
                        // Une coupure sur Android 8 à 10 peut laisser une
                        // réservation vide, dans un sens ou dans l'autre.
                        // Retirer seulement cette réservation si l'autre
                        // exemplaire a la taille annoncée. Il sera revérifié.
                        let other = exclusive(&part, false)?;
                        match (f.metadata()?.len(), other.metadata()?.len()) {
                            (0, n) if e.size == Some(n) => {
                                fs::remove_file(&path)?;
                                continue;
                            }
                            (n, 0) if e.size == Some(n) => fs::remove_file(&part)?,
                            _ => bail!("Deux pièces de reprise incompatibles."),
                        }
                    }
                    files::platform::rename(&f, &path, &part)?;
                }
            }
        }
        drop(guard);
        fs::remove_dir(root).context("Le dossier de travail contient des éléments inconnus.")?;
        Ok(())
    }

    pub fn clear_parts(&self, entries: &[Entry]) -> Result<()> {
        for entry in fs::read_dir(&self.parts)? {
            let path = entry?.path();
            if path.file_name().is_none_or(|n| n != "migration.tmp") {
                piece_index(&path, entries)?;
            }
            drop(open_checked(&path, Kind::File)?);
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    pub fn assemble(&mut self, entries: &[Entry], cancelled: impl Fn() -> bool) -> Result<()> {
        // Tous les verrous doivent tomber avant une récupération sur erreur.
        let mut held = std::mem::take(&mut self.held).into_iter().peekable();
        self.held_size = 0;
        let root = self.ready();
        fs::create_dir(&root)?;
        let _guard = open_checked(&root, Kind::Ancestor)?;
        let mut parent = "";
        let mut dir = root.clone();
        let mut guards = Vec::new();
        let mut buffer = vec![0; files::BLOCK];
        for (i, e) in entries.iter().enumerate() {
            ensure!(!cancelled(), "Réception interrompue.");
            let (folder, name) = e.path.rsplit_once('/').unwrap_or(("", &e.path));
            if folder != parent {
                guards.clear();
                dir.clone_from(&root);
                for component in folder.split('/').filter(|s| !s.is_empty()) {
                    dir.push(component);
                    guards.push(open_checked(&dir, Kind::Ancestor)?);
                }
                parent = folder;
            }
            let dest = dir.join(name);
            let Some(size) = e.size else {
                fs::create_dir(&dest)?;
                continue;
            };
            if size == 0 {
                ensure!(
                    blake3::hash(&[]).to_hex().as_str() == e.hash,
                    "Empreinte de fichier vide incorrecte."
                );
                self.create(&dest)?;
                continue;
            }
            let (mut f, len) = if let Some((_, mut f)) = held.next_if(|(index, _)| *index == i) {
                let len = piece_size(&f)?;
                f.rewind()?;
                (f, len)
            } else {
                self.reopen(&piece(&self.parts, i))?
            };
            ensure!(len == size, "Taille de fichier reçu incorrecte.");
            let hash = files::hash::hash_blocks(&mut f, size, &mut buffer, |_| {
                ensure!(!cancelled(), "Réception interrompue.");
                Ok(())
            })?;
            ensure!(
                hash.to_hex().as_str() == e.hash,
                "Empreinte de fichier incorrecte."
            );
            files::platform::rename(&f, &piece(&self.parts, i), &dest)
                .context("Impossible de classer un fichier reçu.")?;
        }
        Ok(())
    }

    pub fn publish(&self, part: &Path, name: &str) -> Result<PathBuf> {
        let ready = self.ready();
        for i in 0..10_000 {
            let path = if i == 0 {
                part.with_file_name(name)
            } else {
                part.with_file_name(files::numbered(name, "", i))
            };
            match rename_new(&ready, &path) {
                Ok(()) => return Ok(path),
                Err(e)
                    if e.kind() == io::ErrorKind::AlreadyExists
                        || (e.kind() == io::ErrorKind::PermissionDenied
                            && path.symlink_metadata().is_ok()) => {}
                Err(e) => return Err(e).context("Impossible d’enregistrer le dossier reçu."),
            }
        }
        bail!("Trop de dossiers de même nom.")
    }

    pub fn remove(self) -> Result<()> {
        drop(self._parts);
        fs::remove_dir(self.parts)?;
        drop(self.state);
        fs::remove_file(self.root.join("state"))?;
        drop(self._root);
        fs::remove_dir(self.root)?;
        Ok(())
    }
}

#[cfg(target_os = "android")]
fn piece_size(file: &File) -> Result<u64> {
    let info = file.metadata()?;
    files::platform::check_file(&info)?;
    Ok(info.len())
}

#[cfg(windows)]
fn piece_size(file: &File) -> Result<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::*;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: le fichier reste verrouillé pendant l'appel, la sortie est valide.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    ensure!(
        info.nNumberOfLinks == 1
            && info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY)
                == 0,
        "Pièce de reprise invalide."
    );
    Ok(u64::from(info.nFileSizeHigh) << 32 | u64::from(info.nFileSizeLow))
}

fn piece_index(path: &Path, entries: &[Entry]) -> Result<usize> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let index = name
        .strip_suffix(".part")
        .filter(|s| s.len() == 5 && s.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|s| s.parse::<usize>().ok())
        .context("Élément inconnu dans le dossier de reprise.")?;
    ensure!(
        entries
            .get(index)
            .is_some_and(|e| e.size.unwrap_or_default() > 0),
        "Pièce de reprise inconnue."
    );
    Ok(index)
}

pub(crate) fn discard(part: &Path) -> Result<()> {
    let _parents = archives::guard_parents(part)?;
    let mut index = lock_index(part, false)?;
    let root = part.with_extension("tree.part");
    let guard = open_checked(&root, Kind::Directory)?;
    let mut tag = [0; 48];
    open_checked(&root.join("state"), Kind::File)?.read_exact(&mut tag)?;
    let hash = blake3::Hash::from_bytes(tag[8..40].try_into()?);
    let meta = Meta {
        name: String::new(),
        size: u64::from_be_bytes(tag[40..48].try_into()?),
        hash: format!("{}{hash}", super::PREFIX),
    };
    ensure!(tag == marker(&meta)?, "Reprise non reconnue.");
    let entries = read_index(&mut index, &meta)?;
    drop(guard);
    let stage = Stage::open(part, &meta)?;
    stage.recover(&entries)?;
    stage.clear_parts(&entries)?;
    stage.remove()
}

fn busy(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        error.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION as i32)
    }
    #[cfg(target_os = "android")]
    {
        error.kind() == io::ErrorKind::WouldBlock
    }
}

pub(super) fn lock_index(part: &Path, create: bool) -> Result<File> {
    // Le dernier bloc peut encore être en train de s’écrire lors d’une pause.
    for delay in [2, 4, 8, 16, 32, 64, 128, 256, 512] {
        match exclusive(part, create) {
            Err(e) if e.downcast_ref::<io::Error>().is_some_and(busy) => {
                std::thread::sleep(Duration::from_millis(delay))
            }
            result => return result,
        }
    }
    exclusive(part, create)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::manifest;

    #[cfg(target_os = "android")]
    #[test]
    fn interrupted_reservations_preserve_the_complete_piece() -> Result<()> {
        let home = tempfile::tempdir()?;
        let entries = [Entry {
            path: "note".into(),
            size: Some(3),
            hash: blake3::hash(b"abc").to_hex().to_string(),
        }];
        let (_, size, hash) = manifest(&entries)?;
        let meta = Meta {
            name: "Dossier".into(),
            size,
            hash,
        };
        let stage = Stage::open(&home.path().join("test.part"), &meta)?;
        let part = piece(&stage.parts, 0);
        for (src, dst) in [("abc", ""), ("", "abc")] {
            fs::create_dir(stage.ready())?;
            fs::write(&part, src)?;
            fs::write(stage.ready().join("note"), dst)?;
            stage.recover(&entries)?;
            assert_eq!(fs::read(&part)?, b"abc");
        }
        Ok(())
    }

    #[test]
    fn completed_pieces_keep_only_a_bounded_set_of_locked_files() -> Result<()> {
        let home = tempfile::tempdir()?;
        let (_, size, hash) = manifest(&[])?;
        let meta = Meta {
            name: "Dossier".into(),
            size,
            hash,
        };
        let mut stage = Stage::open(&home.path().join("test.part"), &meta)?;
        let block = vec![37; 1024 * 1024];
        for i in 0..33 {
            let mut file = stage.writer(i, 0)?;
            file.write_all(&block)?;
            stage.completed(i, block.len() as u64, file);
        }
        assert!(stage.held_size <= MAX_HELD_SIZE);
        assert!(stage.held.len() <= 32);
        // Même si le système accepte tous les ajustements d'allocation,
        // le 33e fichier doit pouvoir être rouvert indépendamment.
        let path = piece(&stage.parts, 32);
        let (file, len) = stage.reopen(&path)?;
        assert_eq!(len, block.len() as u64);
        drop(file);
        assert_eq!(fs::read(path)?, block);
        Ok(())
    }

    #[test]
    fn held_pieces_are_reread_and_released_on_integrity_failure() -> Result<()> {
        let home = tempfile::tempdir()?;
        let entries = ["first", "corrupt", "last"].map(|name| Entry {
            path: name.to_owned(),
            size: Some(3),
            hash: blake3::hash(b"abc").to_hex().to_string(),
        });
        let (_, size, hash) = manifest(&entries)?;
        let meta = Meta {
            name: "Dossier".into(),
            size,
            hash,
        };
        let mut stage = Stage::open(&home.path().join("test.part"), &meta)?;
        for i in 0..entries.len() {
            let mut f = stage.writer(i, 0)?;
            f.write_all(b"abc")?;
            stage.completed(i, 3, f);
        }
        assert_eq!(stage.held.len(), 3);
        // Aucune substitution ou écriture par un second descripteur.
        #[cfg(windows)]
        assert!(fs::write(piece(&stage.parts, 1), b"xyz").is_err());
        #[cfg(target_os = "android")]
        assert!(stage.reopen(&piece(&stage.parts, 1)).is_err());
        // Simuler une corruption du support via le seul descripteur autorisé.
        let f = &mut stage.held[1].1;
        f.rewind()?;
        f.write_all(b"xyz")?;
        let error = stage.assemble(&entries, || false).unwrap_err();
        assert!(error.to_string().contains("Empreinte"));
        assert!(stage.held.is_empty());
        assert!(stage.ready().join("first").is_file());
        stage.recover(&entries)?;
        stage.clear_parts(&entries)?;
        stage.remove()?;
        assert_eq!(fs::read_dir(home.path())?.count(), 0);
        Ok(())
    }
}
