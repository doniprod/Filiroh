//! Ouverture contrôlée des sources et nettoyage des anciens ZIP de Filiroh.
use anyhow::{Context, Result, ensure};
#[cfg(windows)]
use std::io;
use std::{
    collections::HashSet,
    fs::{self, File, Metadata, OpenOptions},
    path::{Component, Path, PathBuf},
};

const PREFIX: &str = ".filiroh-";

#[cfg(target_os = "android")]
static ANDROID_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

// Seconde racine réservée aux réceptions. Elle ne donne aucun droit de lire
// un chemin public comme source d'une offre à un correspondant.
#[cfg(target_os = "android")]
static DOWNLOADS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub(crate) fn set_downloads(dir: &Path) -> Result<()> {
    ensure!(
        dir.is_absolute()
            && dir.file_name().is_some()
            && !dir.components().any(|c| c == Component::ParentDir)
            && DOWNLOADS.get_or_init(|| dir.to_owned()) == dir,
        "Dossier de réception Android incorrect."
    );
    Ok(())
}

#[cfg(target_os = "android")]
pub(crate) fn downloads() -> Option<&'static Path> {
    DOWNLOADS.get().map(PathBuf::as_path)
}

/// Racine fournie par Android, en dehors de toute commande provenant de la vue.
#[cfg(target_os = "android")]
pub(crate) fn set_android_root(root: &Path) -> Result<()> {
    ensure!(
        root.is_absolute() && !root.components().any(|c| c == Component::ParentDir),
        "Dossier privé Android incorrect."
    );
    open_checked(root, Kind::Directory)?;
    ensure!(
        ANDROID_ROOT.get_or_init(|| root.to_path_buf()) == root,
        "Le dossier privé Android a changé."
    );
    Ok(())
}

fn regular(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    !meta.is_symlink() && (meta.is_file() || meta.is_dir())
}

fn inspect(path: &Path) -> Result<Metadata> {
    let m = path.symlink_metadata().with_context(|| {
        format!(
            "Impossible de lire « {} ». Vérifiez les droits d’accès.",
            path.display()
        )
    })?;
    ensure!(
        regular(&m),
        "Lien, point de réanalyse ou élément spécial refusé dans « {} ».",
        path.display()
    );
    Ok(m)
}

#[derive(PartialEq, Eq)]
pub(crate) enum Kind {
    Ancestor,
    Directory,
    File,
}

// Ouvrir le dernier composant sans suivre de point de réanalyse. Garder les
// répertoires parents ouverts sans partage en suppression pendant la descente.
pub(crate) fn open_checked(path: &Path, kind: Kind) -> Result<File> {
    let (file, _) = open_entry(path, kind, &inspect(path)?)?;
    Ok(file)
}

// Sous Windows, ReadDir fournit déjà les attributs de l’entrée. Ils servent au
// contrôle préalable uniquement. Le type et la taille utilisés pour la copie
// sont vérifiés sur le descripteur ouvert, sans suivre les points de réanalyse.
pub(crate) fn open_entry(path: &Path, kind: Kind, entry: &Metadata) -> Result<(File, u64)> {
    let dir = kind != Kind::File;
    ensure!(
        regular(entry),
        "Lien, point de réanalyse ou élément spécial refusé dans « {} ».",
        path.display()
    );
    ensure!(
        entry.is_dir() == dir,
        "Le type de « {} » a changé.",
        path.display()
    );
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::*;
        // Un explorateur ou un outil de surveillance peut avoir ouvert un
        // ancêtre en écriture. L’interdiction du renommage suffit pour celui-ci.
        opts.share_mode(if kind == Kind::Ancestor {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        } else {
            FILE_SHARE_READ
        });
        if dir {
            // FILE_READ_ATTRIBUTES seul n’empêche pas un renommage concurrent.
            opts.access_mode(FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
        } else {
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN);
        }
    }
    #[cfg(target_os = "android")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
        opts.custom_flags(if dir {
            flags | libc::O_DIRECTORY
        } else {
            flags
        });
    }
    let file = opts.open(path).with_context(|| {
        format!(
            "Impossible d’ouvrir « {} ». Vérifiez les droits d’accès ou fermez le fichier.",
            path.display()
        )
    })?;
    let meta = file.metadata()?;
    ensure!(
        regular(&meta) && meta.is_dir() == dir,
        "Élément remplacé pendant l’envoi de « {} ».",
        path.display()
    );
    #[cfg(target_os = "android")]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            meta.dev() == entry.dev() && meta.ino() == entry.ino(),
            "Élément remplacé pendant l’envoi de « {} ».",
            path.display()
        );
    }
    if !dir {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::*;
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: le descripteur est ouvert et la structure de sortie est initialisée.
            if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
            ensure!(
                info.nNumberOfLinks == 1,
                "Lien physique refusé dans « {} ».",
                path.display()
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                meta.nlink() == 1,
                "Lien physique refusé dans « {} ».",
                path.display()
            );
        }
    }
    Ok((file, meta.len()))
}

pub(crate) fn guard_source(path: &Path) -> Result<Vec<File>> {
    // Les pièces jointes viennent du sélecteur Android. Une copie reçue
    // peut aussi servir de source pour les autres membres d'une discussion.
    #[cfg(target_os = "android")]
    if let Some(root) = ANDROID_ROOT.get() {
        let relative = path
            .strip_prefix(root)
            .context("Source Android incorrecte.")?;
        ensure!(
            relative.components().nth(1).is_some()
                && (relative.starts_with("EnvoisAndroid") || relative.starts_with("Recus")),
            "Ce chemin Android n’est pas partageable."
        );
    }
    guard_parents(path)
}

pub(crate) fn guard_parents(path: &Path) -> Result<Vec<File>> {
    ensure!(
        path.is_absolute() && !path.components().any(|c| c == Component::ParentDir),
        "Chemin à envoyer incorrect."
    );
    // getFilesDir() est la racine privée de l'application. Ses parents
    // système (/data, /data/user, …) ne sont pas lisibles par son UID.
    #[cfg(all(target_os = "android", test))]
    let tmp = std::env::temp_dir();
    #[cfg(target_os = "android")]
    let parents = {
        let root = ANDROID_ROOT.get().map(PathBuf::as_path);
        #[cfg(test)]
        let root = root.or(Some(tmp.as_path()));
        let root = root.context("Stockage privé Android non initialisé.")?;
        // Seul le pont natif fournit ce répertoire. Contrôler aussi le
        // parent Download mais pas les points de montage système en amont.
        let root = downloads()
            .filter(|dir| path.starts_with(dir))
            .and_then(Path::parent)
            .unwrap_or(root);
        let relative = path
            .strip_prefix(root)
            .context("Chemin hors du stockage autorisé de Filiroh.")?;
        path.ancestors().take(relative.components().count() + 1)
    };
    #[cfg(windows)]
    let parents = path.ancestors();
    let parents: Vec<_> = parents
        .skip(1)
        .filter(|p| p.file_name().is_some())
        .collect();
    parents
        .into_iter()
        .rev()
        .map(|p| open_checked(p, Kind::Ancestor))
        .collect()
}

fn component(path: &Path) -> Result<&str> {
    let name = path.file_name().and_then(|s| s.to_str()).with_context(|| {
        format!(
            "Nom non valide pour une archive ZIP dans « {} ».",
            path.display()
        )
    })?;
    ensure!(
        !name.contains(['/', '\\', ':']) && !name.ends_with([' ', '.']),
        "Nom incompatible avec une archive Windows dans « {} ».",
        path.display()
    );
    Ok(name)
}

fn name_tag(name: &str) -> String {
    blake3::hash(name.as_bytes()).to_hex()[..16].to_owned()
}

// Ne retirer qu’un fichier ordinaire appartenant à notre espace privé.
// En particulier, ne jamais effacer récursivement un répertoire du profil.
fn remove_generated(path: &Path) {
    if inspect(path).is_ok_and(|m| m.is_file()) {
        let _ = fs::remove_file(path);
    }
}

/// Au démarrage, avant toute préparation, préserver les lots encore référencés.
pub(crate) fn purge(cache: &Path, referenced: &HashSet<PathBuf>) {
    let Ok(cache) = std::path::absolute(cache) else {
        return;
    };
    let Ok(_parents) = guard_parents(&cache) else {
        return;
    };
    let Ok(_cache) = open_checked(&cache, Kind::Directory) else {
        return;
    };
    let Ok(dirs) = fs::read_dir(&cache) else {
        return;
    };
    let protected: HashSet<_> = referenced
        .iter()
        .filter_map(|path| Some(path.parent()?.file_name()?.to_str()?.to_ascii_lowercase()))
        .collect();
    for dir in dirs.flatten() {
        let path = dir.path();
        let Ok(name) = component(&path) else { continue };
        let Some((id, tag)) = name.strip_prefix(PREFIX).and_then(|s| s.split_once('-')) else {
            continue;
        };
        if id.len() != 32
            || tag.len() != 16
            || !id.bytes().chain(tag.bytes()).all(|b| b.is_ascii_hexdigit())
            || protected.contains(name)
        {
            continue;
        }
        let Ok(guard) = open_checked(&path, Kind::Directory) else {
            continue;
        };
        let Ok(files) = fs::read_dir(&path) else {
            continue;
        };
        for entry in files.flatten() {
            let file = entry.path();
            if component(&file).is_ok_and(|s| s.ends_with(".zip") && name_tag(s) == tag) {
                remove_generated(&file);
            }
        }
        drop(guard);
        let _ = fs::remove_dir(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn purge_only_removes_unreferenced_legacy_archives() -> Result<()> {
        let dir = tempdir()?;
        let cache = dir.path().join("Envois");
        let archive = |name: &str| -> Result<PathBuf> {
            let folder = cache.join(format!("{PREFIX}{}-{}", crate::uid(), name_tag(name)));
            fs::create_dir_all(&folder)?;
            let path = folder.join(name);
            fs::write(&path, b"archive")?;
            Ok(path)
        };
        let saved = archive("ancien.zip")?;
        let orphan = archive("ancien.zip")?;
        let other = orphan.with_file_name("non généré.zip");
        fs::write(&other, b"conserver")?;
        fs::write(cache.join("personnel.zip"), b"conserver")?;
        purge(&cache, &HashSet::from([saved.clone()]));
        assert!(saved.is_file());
        assert!(!orphan.exists());
        assert_eq!(fs::read(&other)?, b"conserver");
        assert_eq!(fs::read(cache.join("personnel.zip"))?, b"conserver");
        purge(&cache, &HashSet::new());
        assert!(!saved.exists());
        assert!(other.exists());
        Ok(())
    }

    #[test]
    fn rejects_type_changes_after_directory_enumeration() -> Result<()> {
        let dir = tempdir()?;
        let item = dir.path().join("élément");
        fs::write(&item, b"abc")?;
        let as_file = inspect(&item)?;
        fs::remove_file(&item)?;
        fs::create_dir(&item)?;
        assert!(open_entry(&item, Kind::File, &as_file).is_err());
        let as_dir = inspect(&item)?;
        fs::remove_dir(&item)?;
        fs::write(&item, b"abc")?;
        assert!(open_entry(&item, Kind::Directory, &as_dir).is_err());
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn parent_locks_allow_monitors_but_prevent_replacement() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::*;
        let dir = tempdir()?;
        let parent = dir.path().join("Documents");
        let source = parent.join("Travail");
        let profile = dir.path().join("Profil");
        fs::create_dir_all(&source)?;
        fs::create_dir(&profile)?;
        let sample = source.join("exemple.txt");
        fs::write(&sample, b"test")?;
        let _monitor = OpenOptions::new()
            .read(true)
            .access_mode(FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&parent)?;
        let _scan = File::open(&sample)?;
        let locks = guard_parents(&sample)?;
        let _file = open_checked(&sample, Kind::File)?;
        drop(_file);
        drop(locks);
        drop(_monitor);
        drop(_scan);
        let guards = guard_parents(&source)?;
        let dst = dir.path().join("Déplacé");
        assert!(fs::rename(&parent, &dst).is_err());
        drop(guards);
        fs::rename(&parent, &dst)?;
        Ok(())
    }
}
