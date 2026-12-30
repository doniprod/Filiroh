//! Transferts Android, stockage privé ou répertoire de réception public.
use anyhow::{Result, ensure};
use std::{
    ffi::CString,
    fs::{self, File, Metadata, OpenOptions},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::Path,
    sync::OnceLock,
};

pub fn configure(opts: &mut OpenOptions, part: bool) {
    // O_NONBLOCK évite de rester bloqué à l'ouverture d'un tube nommé.
    opts.mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    if part {
        // Les pièces sont relues sur le même descripteur pour valider BLAKE3.
        opts.read(true);
    }
}

pub fn check_file(info: &Metadata) -> Result<()> {
    ensure!(
        info.is_file() && info.nlink() == 1,
        "Lien ou fichier spécial non autorisé."
    );
    Ok(())
}

pub fn lock(file: &File) -> io::Result<()> {
    // File::try_lock n'est pas implémenté par la bibliothèque standard sur
    // Android. flock libère le verrou à la fermeture du dernier descripteur.
    // SAFETY: le descripteur reste ouvert pendant l'appel.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if !matches!(error.raw_os_error(), Some(libc::ENOSYS | libc::EOPNOTSUPP)) {
        return Err(error);
    }
    // Certains volumes FUSE n'implémentent pas flock. Le verrou OFD porte
    // également sur le descripteur ouvert et survit aux autres fermetures.
    // SAFETY: les champs entiers nuls désignent toute la plage à partir de 0.
    let mut range: libc::flock = unsafe { std::mem::zeroed() };
    range.l_type = libc::F_WRLCK as _;
    range.l_whence = libc::SEEK_SET as _;
    // SAFETY: le descripteur et la structure restent valides pendant l'appel.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &range) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::WouldBlock {
        return Err(error);
    }
    Err(io::Error::other(format!(
        "Verrou de réception indisponible sur ce stockage ({error})."
    )))
}

pub fn protect(file: &File, _path: &Path) -> Result<()> {
    lock(file)?;
    check_file(&file.metadata()?)
}

// La troncature libère les blocs directement sur le stockage privé Linux.
// Ne pas préallouer la pièce : sa longueur détermine la position de reprise.
pub fn allocate(_file: &File, _len: u64) -> io::Result<()> {
    Ok(())
}

pub fn rename(file: &File, src: &Path, dst: &Path) -> io::Result<()> {
    let handle = file.metadata()?;
    let path = src.symlink_metadata()?;
    if !path.is_file()
        || path.nlink() != 1
        || path.dev() != handle.dev()
        || path.ino() != handle.ino()
    {
        return Err(io::Error::other("Fichier de travail remplacé."));
    }
    rename_new(src, dst)
}

type RenameAt2 = unsafe extern "C" fn(
    libc::c_int,
    *const libc::c_char,
    libc::c_int,
    *const libc::c_char,
    libc::c_uint,
) -> libc::c_int;

pub fn rename_new(src: &Path, dst: &Path) -> io::Result<()> {
    // Bionic expose renameat2 à partir de l'API 30. La résolution dynamique
    // permet de charger la même bibliothèque sur les versions antérieures.
    static RENAME: OnceLock<Option<RenameAt2>> = OnceLock::new();
    let rename = RENAME.get_or_init(|| {
        // SAFETY: nom NUL-terminé, signature de renameat2 dans la libc du
        // processus qui reste chargée pendant toute la durée de l'application.
        unsafe {
            let ptr = libc::dlsym(libc::RTLD_DEFAULT, c"renameat2".as_ptr());
            (!ptr.is_null()).then(|| std::mem::transmute::<*mut libc::c_void, RenameAt2>(ptr))
        }
    });
    if let Some(rename) = rename {
        let from = CString::new(src.as_os_str().as_bytes())?;
        let to = CString::new(dst.as_os_str().as_bytes())?;
        // SAFETY: les deux chaînes restent valides jusqu'au retour.
        let result = unsafe {
            rename(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE as libc::c_uint,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if !matches!(
            error.raw_os_error(),
            Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP)
        ) {
            return Err(error);
        }
    }
    if crate::archives::downloads().is_some_and(|root| dst.starts_with(root)) {
        return Err(io::Error::other(
            "Ce stockage ne permet pas de publier sans écraser un fichier existant.",
        ));
    }
    rename_reserved(src, dst)
}

fn rename_reserved(src: &Path, dst: &Path) -> io::Result<()> {
    // Anciennes versions Android. Réserver exclusivement le nom dans le
    // répertoire privé avant le renommage, sans recopier de données.
    let dir = src.symlink_metadata()?.is_dir();
    if dir {
        fs::create_dir(dst)?;
    } else {
        File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dst)?;
    }
    if let Err(error) = fs::rename(src, dst) {
        let _ = if dir {
            fs::remove_dir(dst)
        } else {
            fs::remove_file(dst)
        };
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{check_name, numbered, open_file};
    use std::os::unix::fs::symlink;

    #[test]
    fn no_replacement_for_files_and_directories_on_both_publication_paths() -> Result<()> {
        let home = tempfile::tempdir()?;
        for publish in [rename_new, rename_reserved] {
            let src = home.path().join("source");
            let dst = home.path().join("destination");
            fs::write(&src, b"abc")?;
            fs::write(&dst, b"xyz")?;
            assert_eq!(
                publish(&src, &dst).unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
            assert_eq!(fs::read(&dst)?, b"xyz");
            fs::remove_file(&dst)?;
            publish(&src, &dst)?;
            assert_eq!(fs::read(&dst)?, b"abc");
            fs::remove_file(&dst)?;

            fs::create_dir(&src)?;
            fs::create_dir(&dst)?;
            fs::write(src.join("élément"), b"abc")?;
            assert_eq!(
                publish(&src, &dst).unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
            fs::remove_dir(&dst)?;
            publish(&src, &dst)?;
            assert_eq!(fs::read(dst.join("élément"))?, b"abc");
            fs::remove_file(dst.join("élément"))?;
            fs::remove_dir(&dst)?;
        }
        Ok(())
    }

    #[test]
    fn file_lock_and_identity_survive_renaming_and_links_are_rejected() -> Result<()> {
        let home = tempfile::tempdir()?;
        let work = home.path().join("work");
        let moved = home.path().join("moved");
        let other = home.path().join("other");
        let (file, _) = open_file(&work, true)?;
        let error = open_file(&work, true).unwrap_err();
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
        fs::rename(&work, &moved)?;
        fs::write(&work, b"xyz")?;
        assert!(rename(&file, &work, &other).is_err());
        assert!(!other.exists());
        assert!(open_file(&moved, true).is_err());
        drop(file);
        // SELinux peut interdire la création de liens physiques à la source.
        match fs::hard_link(&moved, &other) {
            Ok(()) => {
                assert!(open_file(&other, false).is_err());
                assert!(open_file(&moved, true).is_err());
                fs::remove_file(&other)?;
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => assert!(!other.exists()),
            Err(e) => return Err(e.into()),
        }
        symlink(&moved, &other)?;
        assert!(open_file(&other, true).is_err());
        fs::remove_file(&other)?;
        symlink(home.path(), &other)?;
        assert!(open_file(&other.join("work"), false).is_err());
        assert_eq!(fs::read(&work)?, b"xyz");
        Ok(())
    }

    #[test]
    fn duplicate_names_respect_utf8_component_limit() -> Result<()> {
        let name = "猫".repeat(85);
        check_name(&name)?;
        assert!(check_name(&format!("{name}a")).is_err());
        let dir = numbered(&name, "", 9999);
        check_name(&dir)?;
        assert!(dir.ends_with(" (9999)"));
        let file = numbered(&"é".repeat(125), ".jpeg", 10);
        check_name(&file)?;
        assert!(file.ends_with(" (10).jpeg"));
        Ok(())
    }
}
