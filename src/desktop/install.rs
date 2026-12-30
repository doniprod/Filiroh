//! Installation Windows sur le volume du programme, sans script ni élévation.
use anyhow::{Context, Result, bail, ensure};
use filiroh::App;
use std::{
    fs::{self, File},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tempfile::TempDir;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_DELETE_ON_CLOSE,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use zip::ZipArchive;

const EXE: &str = "Filiroh.exe";
const LAUNCHER: &str = "Filiroh-Portable.cmd";
const GUIDE: &str = "Mode d'emploi.txt";
const NOTICES: &str = "Composants.txt";
const PREFIX: &str = ".filiroh-install-";
const TOKEN_LEN: usize = 20;
const PREVIOUS: &str = "FILIROH_PREVIOUS_BUILD";
const SUCCESS: &str = "installation.ok";
// Installer l’exécutable en dernier. Aucun nom de fichier ou chemin du ZIP
// n’est passé au système de fichiers.
const FILES: [(&str, u64); 4] = [
    (LAUNCHER, 4096),
    (GUIDE, 1 << 20),
    (NOTICES, 8 << 20),
    (EXE, 128 << 20),
];

pub(super) struct Prepared {
    directory: PathBuf,
    stage: TempDir,
    _lock: File,
}

pub(super) fn prepare(app: &App, tag: &str) -> Result<Prepared> {
    let package = app.verified_update(tag)?;
    let executable = std::env::current_exe()?;
    ensure!(
        executable
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(EXE)),
        "Le programme doit porter le nom Filiroh.exe pour être mis à jour."
    );
    let directory = executable
        .parent()
        .context("Dossier de Filiroh introuvable.")?;
    Prepared::extract(directory, package, tag.strip_prefix('v').unwrap_or(tag))
}

impl Prepared {
    fn extract(directory: &Path, package: File, version: &str) -> Result<Self> {
        let directory = fs::canonicalize(directory)?;
        // Deux profils peuvent utiliser le même programme. Un seul peut
        // préparer son remplacement. Windows libère le verrou même après arrêt.
        let lock = File::options()
            .create_new(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(directory.join(".filiroh-installation.lock"))
            .context("Vérifiez que le dossier de Filiroh est accessible en écriture et qu’aucune autre mise à jour n’est en cours.")?;
        let stage = tempfile::Builder::new()
            .prefix(PREFIX)
            .rand_bytes(TOKEN_LEN)
            .tempdir_in(&directory)
            .context("Impossible de préparer la mise à jour dans le dossier du programme.")?;
        let mut archive =
            ZipArchive::new(BufReader::new(package)).context("Archive Windows invalide.")?;
        ensure!(
            archive.len() == FILES.len() && !archive.has_overlapping_files()?,
            "Contenu du ZIP Windows inattendu."
        );
        for (name, limit) in FILES {
            check_target(&directory.join(name), name)?;
            let entry = format!("Filiroh-{version}/{name}");
            let mut item = archive
                .by_name(&entry)
                .with_context(|| format!("{name} manque dans le ZIP Windows."))?;
            let size = item.size();
            ensure!(
                item.name_raw() == entry.as_bytes()
                    && item.is_file()
                    && !item.encrypted()
                    && item
                        .unix_mode()
                        .is_none_or(|m| matches!(m & 0o170000, 0 | 0o100000))
                    && (1..=limit).contains(&size),
                "Entrée du ZIP Windows invalide pour {name}."
            );
            let mut file = File::create_new(stage.path().join(name))?;
            let count =
                io::copy(&mut item.by_ref().take(size + 1), &mut file).with_context(|| {
                    format!("Impossible d’extraire {name}. Vérifiez la place disponible.")
                })?;
            ensure!(count == size, "Taille de {name} incorrecte.");
            file.sync_all()?;
        }
        check_executable(&stage.path().join(EXE))
            .context("Le programme téléchargé est invalide pour Windows x64.")?;
        Ok(Self {
            directory,
            stage,
            _lock: lock,
        })
    }

    pub(super) fn restart(self, profile: Option<&Path>) -> Result<()> {
        self.replace(|path, token| {
            let mut command = Command::new(path);
            command.env(PREVIOUS, token);
            if let Some(profile) = profile {
                command.arg("--profile").arg(profile);
            }
            command.spawn().context("Impossible de relancer Filiroh.")?;
            Ok(())
        })
    }

    fn replace(self, launch: impl FnOnce(&Path, &str) -> Result<()>) -> Result<()> {
        let token = self
            .stage
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix(PREFIX))
            .context("Dossier d’installation invalide.")?
            .to_owned();
        let mut moves = Vec::with_capacity(FILES.len() * 2);
        let mut relocate = |from: PathBuf, to: PathBuf| -> Result<()> {
            move_file(&from, &to)?;
            moves.push((from, to));
            Ok(())
        };
        let apply = || -> Result<()> {
            for (name, _) in FILES {
                let target = self.directory.join(name);
                if check_target(&target, name)? {
                    relocate(
                        target.clone(),
                        self.stage.path().join(format!("{name}.old")),
                    )?;
                }
                relocate(self.stage.path().join(name), target)?;
            }
            launch(&self.directory.join(EXE), &token)
        };
        if let Err(error) = apply() {
            // Lancer toutes les restaurations même si un fichier est verrouillé.
            let mut failed = false;
            for (before, after) in moves.into_iter().rev() {
                if move_file(&after, &before).is_err() {
                    failed = true;
                }
            }
            if failed {
                let backup = self.stage.keep();
                bail!(
                    "Installation interrompue. Les fichiers de secours ont été conservés dans {}. {error:#}",
                    backup.display()
                );
            }
            return Err(
                error.context("Mise à jour impossible. L’ancienne version a été conservée.")
            );
        }
        // Windows conserve l’image de l’ancien programme jusqu’à sa sortie.
        // Seule la nouvelle instance peut terminer le nettoyage. Une sauvegarde
        // laissée après un échec ne reçoit jamais ce marqueur.
        let stage = self.stage.keep();
        if let Ok(mut marker) = File::create_new(stage.join(SUCCESS)) {
            let _ = marker.write_all(token.as_bytes());
        }
        Ok(())
    }
}

pub(super) fn cleanup_previous_build() {
    let (Ok(token), Ok(exe)) = (std::env::var(PREVIOUS), std::env::current_exe()) else {
        return;
    };
    let Some(parent) = exe.parent().map(Path::to_owned) else {
        return;
    };
    // Aucun parcours du dossier des programmes. L’ancien processus peut
    // encore retenir son exécutable pendant les premiers instants.
    let _ = std::thread::Builder::new().spawn(move || {
        for _ in 0..25 {
            if cleanup(&parent, &token).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
}

fn cleanup(parent: &Path, token: &str) -> Result<()> {
    ensure!(
        token.len() == TOKEN_LEN && token.bytes().all(|c| c.is_ascii_alphanumeric()),
        "Identifiant incorrect."
    );
    let stage = fs::canonicalize(parent)?.join(format!("{PREFIX}{token}"));
    // Ouvrir le répertoire lui-même, sans suivre les jonctions. Refuser un
    // renommage ou une substitution du répertoire durant les contrôles.
    let guard = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&stage)?;
    let meta = guard.metadata()?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Dossier de sauvegarde inattendu."
    );
    let marker = stage.join(SUCCESS);
    let mut previous = Vec::new();
    for entry in fs::read_dir(&stage)? {
        let path = entry?.path();
        let info = path.symlink_metadata()?;
        ensure!(
            info.is_file() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Élément inattendu dans la sauvegarde."
        );
        if path != marker {
            ensure!(
                FILES
                    .iter()
                    .any(|(file, _)| path == stage.join(format!("{file}.old"))),
                "Fichier inconnu dans la sauvegarde."
            );
            previous.push(path);
        }
    }
    let mut proof = Vec::new();
    File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&marker)?
        .take(TOKEN_LEN as u64 + 1)
        .read_to_end(&mut proof)?;
    ensure!(proof == token.as_bytes(), "Installation non confirmée.");
    for path in previous {
        fs::remove_file(path)?;
    }
    fs::remove_file(marker)?;
    drop(guard);
    fs::remove_dir(stage)?;
    Ok(())
}

fn check_target(path: &Path, name: &str) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound && name != EXE => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        metadata.is_file() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Le fichier {name} ne peut pas être remplacé en toute sécurité."
    );
    // Un programme copié seul peut partager le dossier d’autres applications.
    // Conserver les fichiers homonymes étrangers à la distribution.
    if name != EXE {
        let mut head = Vec::new();
        File::open(path)?.take(256).read_to_end(&mut head)?;
        let known = match name {
            LAUNCHER => {
                let expected = include_str!("../../Filiroh-Portable.cmd");
                metadata.len() == head.len() as u64
                    && std::str::from_utf8(&head).is_ok_and(|s| s.lines().eq(expected.lines()))
            }
            GUIDE => head.starts_with(b"\xef\xbb\xbfFILIROH   |"),
            NOTICES => head.starts_with(b"\xef\xbb\xbfFiliroh | Composants"),
            _ => false,
        };
        ensure!(
            known,
            "Un autre fichier nommé {name} est présent. Déplacez-le avant la mise à jour."
        );
    }
    Ok(true)
}

fn check_executable(path: &Path) -> Result<()> {
    let mut file = File::open(path)?;
    let mut header = [0; 64];
    file.read_exact(&mut header)?;
    ensure!(&header[..2] == b"MZ", "En-tête DOS manquant.");
    let offset = u32::from_le_bytes(header[60..64].try_into().unwrap());
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut pe = [0; 6];
    file.read_exact(&mut pe)?;
    ensure!(&pe == b"PE\0\0\x64\x86", "En-tête x64 manquant.");
    Ok(())
}

// Contrairement à std::fs::rename, ne jamais écraser une destination apparue
// pendant l’opération, y compris au cours d’une restauration.
fn move_file(from: &Path, to: &Path) -> Result<()> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (src, dst) = (wide(from), wide(to));
    // SAFETY: chemins locaux UTF-16 terminés par NUL et valides pendant l’appel.
    if unsafe { MoveFileExW(src.as_ptr(), dst.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error())
            .context("Impossible de remplacer un fichier de Filiroh.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn binary() -> Vec<u8> {
        let mut bytes = vec![0; 64];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 64;
        bytes.extend_from_slice(b"PE\0\0\x64\x86");
        bytes
    }

    fn package(change: &str) -> Result<File> {
        let mut zip = ZipWriter::new(tempfile::tempfile()?);
        let options = SimpleFileOptions::default();
        for (name, _) in FILES {
            let path = format!("Filiroh-1.0.0/{name}");
            match (name, change) {
                (GUIDE, "link") => {
                    zip.add_symlink(path, "../Profil", options)?;
                    continue;
                }
                (GUIDE, "missing") => continue,
                (GUIDE, "escape") => zip.start_file("Filiroh-1.0.0/../Profil/secret", options)?,
                _ => zip.start_file(path, options)?,
            }
            match (name, change) {
                (EXE, "invalid") => zip.write_all(b"message")?,
                (EXE, _) => zip.write_all(&binary())?,
                (LAUNCHER, "oversize") => zip.write_all(&[0; 4097])?,
                (LAUNCHER, _) => zip.write_all(include_bytes!("../../Filiroh-Portable.cmd"))?,
                _ => zip.write_all(b"nouveau")?,
            }
        }
        let mut file = zip.finish()?;
        file.rewind()?;
        Ok(file)
    }

    fn distribution() -> Result<TempDir> {
        let dir = tempfile::Builder::new()
            .prefix("Filiroh été & PC ")
            .tempdir()?;
        fs::write(dir.path().join(EXE), b"ancien")?;
        fs::create_dir(dir.path().join("Profil"))?;
        fs::write(dir.path().join("Profil/secret"), b"secret")?;
        fs::write(dir.path().join(GUIDE), b"\xef\xbb\xbfFILIROH   | version 0")?;
        fs::write(
            dir.path().join(NOTICES),
            b"\xef\xbb\xbfFiliroh | Composants",
        )?;
        Ok(dir)
    }

    #[test]
    fn replaces_only_distribution_files_including_portable_paths() -> Result<()> {
        let dir = distribution()?;
        let prepared = Prepared::extract(dir.path(), package("")?, "1.0.0")?;
        assert!(Prepared::extract(dir.path(), package("")?, "1.0.0").is_err());
        let mut ticket = String::new();
        prepared.replace(|exe, token| {
            ticket = token.to_owned();
            assert_eq!(fs::read(exe)?, binary());
            assert!(dir.path().join(LAUNCHER).exists());
            assert_eq!(fs::read(dir.path().join(NOTICES))?, b"nouveau");
            Ok(())
        })?;
        assert_eq!(fs::read(dir.path().join("Profil/secret"))?, b"secret");
        cleanup(dir.path(), &ticket)?;
        assert_eq!(fs::read_dir(dir.path())?.count(), 5);
        Ok(())
    }

    #[test]
    fn restores_all_files_after_interrupted_install_or_restart_failure() -> Result<()> {
        for interrupted in [true, false] {
            let dir = distribution()?;
            let prepared = Prepared::extract(dir.path(), package("")?, "1.0.0")?;
            if interrupted {
                fs::remove_file(prepared.stage.path().join(EXE))?;
            }
            let result = prepared.replace(|_, _| {
                assert!(!interrupted);
                bail!("Erreur simulée")
            });
            assert!(result.is_err());
            assert_eq!(fs::read(dir.path().join(EXE))?, b"ancien");
            assert_eq!(
                fs::read(dir.path().join(GUIDE))?,
                b"\xef\xbb\xbfFILIROH   | version 0"
            );
            assert_eq!(
                fs::read(dir.path().join(NOTICES))?,
                b"\xef\xbb\xbfFiliroh | Composants"
            );
            assert_eq!(fs::read(dir.path().join("Profil/secret"))?, b"secret");
            assert!(!dir.path().join(LAUNCHER).exists());
            assert_eq!(fs::read_dir(dir.path())?.count(), 4);
        }
        Ok(())
    }

    #[test]
    fn rejects_unexpected_paths_links_sizes_content_and_user_files() -> Result<()> {
        let dir = distribution()?;
        for change in ["escape", "link", "missing", "oversize", "invalid"] {
            assert!(
                Prepared::extract(dir.path(), package(change)?, "1.0.0").is_err(),
                "{change}"
            );
        }
        assert!(Prepared::extract(dir.path(), package("")?, "1.0.1").is_err());
        fs::write(dir.path().join(NOTICES), b"personnel")?;
        assert!(Prepared::extract(dir.path(), package("")?, "1.0.0").is_err());
        assert_eq!(fs::read(dir.path().join(NOTICES))?, b"personnel");
        assert_eq!(fs::read(dir.path().join("Profil/secret"))?, b"secret");
        assert_eq!(fs::read_dir(dir.path())?.count(), 4);
        Ok(())
    }

    #[test]
    fn cleanup_requires_success_and_rejects_foreign_files() -> Result<()> {
        let dir = distribution()?;
        let token = "a".repeat(TOKEN_LEN);
        let stage = dir.path().join(format!("{PREFIX}{token}"));
        fs::create_dir(&stage)?;
        let old = stage.join(format!("{EXE}.old"));
        fs::write(&old, b"backup")?;
        assert!(cleanup(dir.path(), "../Profil").is_err());
        assert!(cleanup(dir.path(), &token).is_err());
        fs::write(stage.join(SUCCESS), "b".repeat(TOKEN_LEN))?;
        assert!(cleanup(dir.path(), &token).is_err());
        fs::write(stage.join(SUCCESS), &token)?;
        fs::write(stage.join("document"), b"personnel")?;
        assert!(cleanup(dir.path(), &token).is_err());
        assert_eq!(fs::read(stage.join("document"))?, b"personnel");
        assert_eq!(fs::read(&old)?, b"backup");
        fs::remove_file(stage.join("document"))?;
        let busy = File::options().read(true).share_mode(0).open(&old)?;
        assert!(cleanup(dir.path(), &token).is_err());
        drop(busy);
        cleanup(dir.path(), &token)?;
        assert!(!stage.exists());
        assert_eq!(fs::read(dir.path().join("Profil/secret"))?, b"secret");
        Ok(())
    }

    #[test]
    fn cleanup_never_follows_a_directory_link() -> Result<()> {
        let dir = distribution()?;
        let other = tempfile::tempdir()?;
        let token = "z".repeat(TOKEN_LEN);
        let stage = dir.path().join(format!("{PREFIX}{token}"));
        fs::write(other.path().join(SUCCESS), &token)?;
        fs::write(other.path().join("Filiroh.exe.old"), b"secret")?;
        if let Err(error) = std::os::windows::fs::symlink_dir(other.path(), &stage) {
            // Un compte sans privilège de création des liens sur Windows
            // peut exécuter les autres tests sans passer en administrateur.
            if matches!(error.raw_os_error(), Some(1314 | 50)) {
                return Ok(());
            }
            return Err(error.into());
        }
        assert!(cleanup(dir.path(), &token).is_err());
        assert_eq!(fs::read(other.path().join("Filiroh.exe.old"))?, b"secret");
        Ok(())
    }
}
