//! Flux bidirectionnel Iroh après acceptation de la requête Fetch.
//! Demandeur → source : position de reprise u64 BE, FIN.
//! Source → demandeur : 0 (vérification en cours, répétable), puis 1 et les
//! octets restant à envoyer, ou 2 si la source est indisponible, puis FIN.
//! Sur le SendStream d'Iroh, AsyncWrite::shutdown appelle finish().

use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{mpsc, oneshot, watch},
    task::spawn_blocking,
    time::timeout,
};

#[path = "files/hash.rs"]
pub(crate) mod hash;

pub(crate) const BLOCK: usize = 256 * 1024;
const IDLE: Duration = Duration::from_secs(45);
const MAX_SIZE: u64 = (1 << 53) - 1; // Entier représentable exactement par l'interface.

#[derive(Debug, Clone, Hash, serde::Serialize, serde::Deserialize)]
pub struct Meta {
    pub name: String,
    pub size: u64,
    pub hash: String,
}

impl Meta {
    pub(crate) fn is_tree(&self) -> bool {
        self.hash.starts_with(crate::tree::PREFIX)
    }
}

pub(crate) fn unsafe_name_char(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            | '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}')
}

pub(crate) fn check_name(name: &str) -> Result<()> {
    #[cfg(target_os = "android")]
    ensure!(
        name.len() <= libc::NAME_MAX as usize,
        "Nom trop long pour le stockage Android."
    );
    let lower = name.to_ascii_lowercase();
    let base = lower.split('.').next().unwrap_or_default().trim_end();
    let device = matches!(base, "con" | "conin$" | "conout$" | "prn" | "aux" | "nul")
        || base
            .strip_prefix("com")
            .or_else(|| base.strip_prefix("lpt"))
            .is_some_and(|s| {
                matches!(
                    s,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            });
    let reserved = lower.starts_with(".filiroh-") && lower.ends_with(".part");
    // Un seul composant, y compris si l'autre poste a des conventions différentes.
    // Interdire notamment les flux NTFS, le masquage d'extension et les noms de travail.
    ensure!(
        !name.is_empty()
            && name.encode_utf16().count() <= 240
            && !name.ends_with([' ', '.'])
            && !name.starts_with(' ')
            && !device
            && !reserved
            && !name.chars().any(unsafe_name_char),
        "Nom de fichier incompatible avec Windows ou non autorisé."
    );
    Ok(())
}

pub(crate) fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub(crate) fn check_size(size: u64) -> Result<()> {
    ensure!(size <= MAX_SIZE, "Taille de fichier non prise en charge.");
    Ok(())
}

/// Métadonnées locales provisoires. Ne pas transmettre avant le calcul de l'empreinte.
pub fn draft(name: String, size: u64) -> Result<Meta> {
    check_name(&name)?;
    check_size(size)?;
    Ok(Meta {
        name,
        size,
        hash: String::new(),
    })
}

pub fn validate(meta: &Meta) -> Result<()> {
    check_name(&meta.name)?;
    check_size(meta.size)?;
    let digest = match meta.hash.strip_prefix(crate::tree::PREFIX) {
        Some(h) => {
            ensure!(meta.size >= 6, "Dossier incomplet.");
            h
        }
        None => &meta.hash,
    };
    ensure!(is_hex(digest, 64), "Empreinte BLAKE3 incorrecte.");
    Ok(())
}

pub(crate) fn part_path(dir: &Path, token: &str) -> Result<PathBuf> {
    ensure!(
        is_hex(token, 32),
        "Identifiant de téléchargement incorrect."
    );
    Ok(dir.join(format!(".filiroh-{token}.part")))
}

pub fn partial_size(dir: &Path, token: &str) -> u64 {
    part_path(dir, token)
        .ok()
        .and_then(|path| {
            let m = path.symlink_metadata().ok()?;
            if !m.is_file() || is_link(&m) {
                return None;
            }
            Some(crate::tree::partial_size(&path).unwrap_or(m.len()))
        })
        .unwrap_or(0)
}

pub(crate) fn check_directory(dir: &Path) -> Result<()> {
    #[cfg(target_os = "android")]
    let _parents = crate::archives::guard_parents(dir)?;
    let m = dir.symlink_metadata()?;
    ensure!(
        m.is_dir() && !is_link(&m),
        "Le dossier de réception doit être un dossier local sans lien."
    );
    Ok(())
}

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub fn discard(dir: &Path, token: &str) -> Result<()> {
    let path = part_path(dir, token)?;
    if !dir.try_exists()? {
        return Ok(());
    }
    check_directory(dir)?;
    let m = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    ensure!(m.is_file() && !is_link(&m), "Fichier de reprise incorrect.");
    if path.with_extension("tree.part").try_exists()? {
        crate::tree::discard(&path)?;
    }
    // Après abandon de la future, Tokio peut encore terminer l'écriture
    // d'un bloc sur un autre thread. Garder le verrou jusqu'à sa fermeture.
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
        for wait in [1, 2, 4, 8, 16, 32, 64] {
            match fs::remove_file(&path) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
                    std::thread::sleep(Duration::from_millis(wait));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(fs::remove_file(path)?)
}

fn open_file(path: &Path, part: bool) -> Result<(File, u64)> {
    #[cfg(target_os = "android")]
    let _parents = if part {
        crate::archives::guard_parents(path)?
    } else {
        crate::archives::guard_source(path)?
    };
    let mut opts = fs::OpenOptions::new();
    opts.read(true).write(part).create(part);
    platform::configure(&mut opts, part);
    let file = opts.open(path).context(
        "Impossible d’ouvrir le fichier. Vérifiez son emplacement et les droits d’accès.",
    )?;
    #[cfg(target_os = "android")]
    if part {
        platform::lock(&file)?;
    }
    let m = file.metadata()?;
    #[cfg(windows)]
    {
        ensure!(m.is_file() && !is_link(&m), "Fichier ou lien non autorisé.");
        if part {
            platform::protect(&file, path)?;
        }
    }
    #[cfg(target_os = "android")]
    platform::check_file(&m)?;
    Ok((file, m.len()))
}

pub(crate) fn reporter(progress: impl Fn(u64), total: u64) -> impl FnMut(u64) {
    let mut last = None;
    move |done| {
        if done == total || last.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(100))
        {
            last = Some(Instant::now());
            progress(done);
        }
    }
}

pub(crate) async fn prepare_selection(
    path: &Path,
    tree: bool,
    progress: impl Fn(u64),
) -> Result<Meta> {
    if tree {
        crate::tree::prepare(path, progress).await
    } else {
        prepare(path, progress).await
    }
}

pub async fn prepare(path: &Path, progress: impl Fn(u64)) -> Result<Meta> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("Nom de fichier non valide.")?
        .to_owned();
    check_name(&name)?;
    let source = path.to_owned();
    let (updates, mut rx) = watch::channel(0);
    let worker = spawn_blocking(move || {
        let (mut file, size) = open_file(&source, false)?;
        check_size(size)?;
        let mut last = Instant::now();
        let hash = hash::digest(&mut file, size, &mut buffer(size), |n| {
            ensure!(!updates.is_closed(), "Préparation interrompue.");
            if last.elapsed() >= Duration::from_millis(100) {
                let _ = updates.send(n);
                last = Instant::now();
            }
            Ok(())
        })?;
        anyhow::Ok(Meta { name, size, hash })
    });
    progress(0);
    while rx.changed().await.is_ok() {
        progress(*rx.borrow_and_update());
    }
    let meta = worker.await??;
    progress(meta.size);
    Ok(meta)
}

fn buffer(size: u64) -> Vec<u8> {
    vec![0; size.min(BLOCK as u64) as usize]
}

fn send_file(
    path: PathBuf,
    meta: Meta,
    offset: u64,
    output: mpsc::Sender<Vec<u8>>,
    mut spares: mpsc::Receiver<Vec<u8>>,
) -> Result<()> {
    // Même descripteur verrouillé pour la vérification et l'envoi. Ne
    // jamais transmettre une autre version, même de taille identique.
    let (mut file, size) = open_file(&path, false)?;
    let mut buf = buffer(size);
    ensure!(
        size == meta.size
            && hash::digest(&mut file, size, &mut buf, |_| {
                ensure!(!output.is_closed(), "Envoi interrompu.");
                Ok(())
            })? == meta.hash,
        "Le fichier d’origine a changé. Proposez-le à nouveau."
    );
    if size <= BLOCK as u64 {
        // Le bloc vérifié contient déjà le fichier complet.
        return output.blocking_send(buf).context("Envoi interrompu.");
    }
    file.seek(SeekFrom::Start(offset))?;
    output
        .blocking_send(Vec::new())
        .context("Envoi interrompu.")?;
    let mut remaining = size - offset;
    while remaining > 0 {
        let n = remaining.min(BLOCK as u64) as usize;
        file.read_exact(&mut buf[..n])
            .context("Fichier d’origine illisible.")?;
        buf.truncate(n);
        output.blocking_send(buf).context("Envoi interrompu.")?;
        remaining -= n as u64;
        if remaining == 0 {
            break;
        }
        buf = spares.try_recv().unwrap_or_else(|_| buffer(remaining));
    }
    Ok(())
}

async fn network<T>(op: impl Future<Output = io::Result<T>>) -> Result<T> {
    timeout(IDLE, op)
        .await
        .context("Transfert sans réponse.")?
        .context("Connexion interrompue pendant le transfert.")
}

pub async fn serve(
    path: &Path,
    meta: &Meta,
    tx: &mut (impl AsyncWrite + Unpin),
    rx: &mut (impl AsyncRead + Unpin),
    progress: impl Fn(u64),
) -> Result<()> {
    validate(meta)?;
    let done = network(rx.read_u64()).await?;
    ensure!(
        done <= meta.size && network(rx.read(&mut [0])).await? == 0,
        "Position de reprise incorrecte."
    );
    progress(done);
    if meta.is_tree() {
        return crate::tree::serve(path, meta, done, tx, progress).await;
    }
    let source = path.to_owned();
    let target = meta.clone();
    send_blocks(meta.size, done, tx, progress, move |output, spares| {
        send_file(source, target, done, output, spares)
    })
    .await
}

/// Le premier bloc est le préfixe vérifié (index, petit fichier ou vide).
/// Ensuite, le producteur lit à partir de la position de reprise. Deux blocs
/// au plus sont en attente entre le disque et QUIC.
pub(crate) async fn send_blocks(
    size: u64,
    offset: u64,
    tx: &mut (impl AsyncWrite + Unpin),
    progress: impl Fn(u64),
    producer: impl FnOnce(mpsc::Sender<Vec<u8>>, mpsc::Receiver<Vec<u8>>) -> Result<()> + Send + 'static,
) -> Result<()> {
    let (output, mut rx) = mpsc::channel(2);
    let (pool, spares) = mpsc::channel(3);
    let worker = spawn_blocking(move || producer(output, spares));
    let mut data = loop {
        match timeout(Duration::from_secs(5), rx.recv()).await {
            Ok(Some(header)) => break header,
            Ok(None) => {
                let _ = network(tx.write_u8(2)).await;
                let _ = network(tx.shutdown()).await;
                worker.await??;
                bail!("Source indisponible.");
            }
            Err(_) => network(tx.write_u8(0)).await?,
        }
    };
    network(tx.write_u8(1)).await?;
    let mut done = offset;
    let mut report = reporter(progress, size);
    report(done);
    let mut start = offset.min(data.len() as u64) as usize;
    loop {
        while start < data.len() {
            let n = network(tx.write(&data[start..])).await?;
            ensure!(n != 0, "Envoi interrompu.");
            start += n;
            done += n as u64;
            report(done);
        }
        if data.len() == BLOCK {
            let _ = pool.try_send(data);
        }
        let Some(next) = rx.recv().await else { break };
        data = next;
        start = 0;
    }
    worker.await??;
    ensure!(done == size, "Envoi incomplet.");
    network(tx.shutdown()).await?;
    Ok(())
}

pub(crate) async fn read_status(rx: &mut (impl AsyncRead + Unpin)) -> Result<()> {
    loop {
        match network(rx.read_u8()).await? {
            0 => continue,
            1 => break,
            2 => bail!("Le fichier d’origine a changé ou n’est plus disponible."),
            _ => bail!("Réponse de transfert incorrecte."),
        }
    }
    Ok(())
}

pub(crate) async fn read_block(
    rx: &mut (impl AsyncRead + Unpin),
    buf: &mut [u8],
    remaining: u64,
) -> Result<(usize, bool)> {
    let mut n = network(rx.read(buf)).await?;
    if n == 0 {
        return Ok((0, true));
    }
    // QUIC peut livrer de très petits fragments. Les regrouper dans le
    // tampon existant évite de solliciter un thread d’écriture pour chacun.
    // Sur un lien lent, borner l’attente pour préserver la reprise et la
    // progression. Une lecture déjà terminée reste comptée après le délai.
    let goal = remaining.min(128 * 1024) as usize;
    let mut eof = false;
    if n < goal {
        let fill = async {
            while n < goal {
                let k = rx.read(&mut buf[n..]).await?;
                if k == 0 {
                    eof = true;
                    break;
                }
                n += k;
            }
            io::Result::Ok(())
        };
        if let Ok(result) = timeout(Duration::from_millis(40), fill).await {
            result.context("Connexion interrompue pendant le transfert.")?;
        }
    }
    ensure!(
        n as u64 <= remaining,
        "Données dépassant la taille annoncée."
    );
    Ok((n, eof))
}

// Les tests de flux et le banc local utilisent une connexion déjà ouverte.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn download(
    dir: &Path,
    token: &str,
    meta: &Meta,
    tx: &mut (impl AsyncWrite + Unpin),
    rx: &mut (impl AsyncRead + Unpin),
    progress: impl Fn(u64),
) -> Result<PathBuf> {
    download_from(
        dir,
        token,
        meta,
        |done| async move {
            network(tx.write_u64(done)).await?;
            network(tx.shutdown()).await?;
            Ok(rx)
        },
        progress,
    )
    .await
}

/// La position exacte est connue une fois le fichier de travail verrouillé.
/// L'appelant peut alors envoyer requête et position dans le même aller.
pub(crate) async fn download_from<R: AsyncRead + Unpin, F: Future<Output = Result<R>>>(
    dir: &Path,
    token: &str,
    meta: &Meta,
    open: impl FnOnce(u64) -> F,
    progress: impl Fn(u64),
) -> Result<PathBuf> {
    validate(meta)?;
    let part = part_path(dir, token)?;
    #[cfg(target_os = "android")]
    if !dir.try_exists()? {
        crate::archives::guard_parents(dir)?;
    }
    tokio::fs::create_dir_all(dir)
        .await
        .context("Impossible de créer le dossier de réception.")?;
    check_directory(dir)?;
    if meta.is_tree() {
        return crate::tree::download(&part, meta, open, progress).await;
    }
    // Créer la pièce avant de déléguer, pour éviter une création tardive
    // en cas d'annulation. Le même descripteur reste ouvert jusqu'au renommage.
    let (mut file, done) = open_file(&part, true)?;
    let size = meta.size;
    let expected = meta.hash.clone();
    ensure!(done <= size, "Fichier de reprise trop grand.");
    let ready = receive_into(size, open, progress, move |input, cancel| {
        file.seek(SeekFrom::Start(done))?;
        input.consume(done, |bytes| {
            ensure!(!cancel.is_closed(), "Réception interrompue.");
            file.write_all(bytes)
                .context("Écriture impossible. Vérifiez l’espace disponible.")
        })?;
        file.sync_all()?;
        file.rewind()?;
        // Relire aussi les octets reçus avant une éventuelle reprise.
        let hash = hash::digest(&mut file, size, &mut buffer(size), |_| {
            ensure!(!cancel.is_closed(), "Vérification interrompue.");
            Ok(())
        })?;
        if hash != expected {
            file.set_len(0)?;
            bail!("Empreinte incorrecte. Reprenez le transfert depuis le début.");
        }
        Ok(file)
    })
    .await?;
    publish(ready, &part, &meta.name)
}

enum Input {
    Data(Vec<u8>, usize),
    Fin,
}

pub(crate) struct Blocks {
    start: oneshot::Sender<u64>,
    blocks: mpsc::Receiver<Input>,
    pool: mpsc::Sender<Vec<u8>>,
}

impl Blocks {
    pub(crate) fn consume(
        mut self,
        offset: u64,
        mut write: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        self.start
            .send(offset)
            .map_err(|_| anyhow::anyhow!("Réception interrompue."))?;
        while let Some(input) = self.blocks.blocking_recv() {
            match input {
                Input::Data(bytes, n) => {
                    write(&bytes[..n])?;
                    let _ = self.pool.try_send(bytes);
                }
                Input::Fin => return Ok(()),
            }
        }
        bail!("Réception interrompue.")
    }
}

/// Un seul travailleur écrit et contrôle les octets sur disque. Le réseau
/// peut avancer de deux blocs, sans recopier les données à chaque écriture.
/// Seul un FIN explicite après le dernier octet autorise la vérification.
pub(crate) async fn receive_into<
    R: AsyncRead + Unpin,
    F: Future<Output = Result<R>>,
    T: Send + 'static,
>(
    size: u64,
    open: impl FnOnce(u64) -> F,
    progress: impl Fn(u64),
    write: impl FnOnce(Blocks, oneshot::Sender<()>) -> Result<T> + Send + 'static,
) -> Result<T> {
    let (start, offset) = oneshot::channel();
    let (sender, blocks) = mpsc::channel(2);
    let (cancel, _lifetime) = oneshot::channel::<()>();
    let (pool, mut buffers) = mpsc::channel(3);
    let mut worker = spawn_blocking(move || {
        write(
            Blocks {
                start,
                blocks,
                pool,
            },
            cancel,
        )
    });
    let network = async {
        let Ok(mut done) = offset.await else {
            return Ok::<_, anyhow::Error>(());
        };
        progress(done);
        // Attendre que le disque ait validé (et, si nécessaire, converti)
        // la reprise avant d'ouvrir le flux. Aucune double ouverture.
        let mut rx = open(done).await?;
        read_status(&mut rx).await?;
        let mut report = reporter(progress, size);
        report(done);
        loop {
            let mut buf = buffers
                .try_recv()
                .unwrap_or_else(|_| buffer(size - done + 1));
            let (n, eof) = read_block(&mut rx, &mut buf, size - done).await?;
            if n > 0 {
                if sender.send(Input::Data(buf, n)).await.is_err() {
                    return Ok(());
                }
                done += n as u64;
                report(done);
            }
            if eof {
                break;
            }
        }
        ensure!(
            done == size,
            "Transfert interrompu. Vous pouvez le reprendre."
        );
        let _ = sender.send(Input::Fin).await;
        Ok(())
    };
    tokio::select! {
        result=&mut worker=>result?,
        result=network=>{
            drop(sender);
            if let Err(error)=result {
                // Une coupure réseau laisse le temps de terminer le dernier bloc.
                let _=worker.await;
                return Err(error);
            }
            worker.await?
        }
    }
}

pub(crate) fn numbered(stem: &str, suffix: &str, i: u32) -> String {
    let number = format!(" ({i})");
    // NAME_MAX compte les octets UTF-8. Conserver l'extension et ne jamais
    // couper une séquence multioctet pour faire de la place au numéro.
    #[cfg(target_os = "android")]
    let stem = {
        let limit = libc::NAME_MAX as usize - number.len();
        let end = stem.floor_char_boundary(limit.saturating_sub(suffix.len()));
        if end == 0 {
            // Extension exceptionnellement longue : numéroter le nom entier.
            let name = format!("{stem}{suffix}");
            return format!("{}{}", &name[..name.floor_char_boundary(limit)], number);
        }
        &stem[..end]
    };
    format!("{stem}{number}{suffix}")
}

fn publish(file: File, part: &Path, name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Nom incorrect.")?;
    let suffix = &name[stem.len()..];
    for i in 0..10_000 {
        let dst = if i == 0 {
            part.with_file_name(name)
        } else {
            part.with_file_name(numbered(stem, suffix, i))
        };
        // L'opération de publication elle-même refuse l'écrasement, y compris
        // si deux transferts homonymes se terminent au même instant.
        match platform::rename(&file, part, &dst) {
            Ok(()) => return Ok(dst),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e).context("Impossible d’enregistrer le fichier reçu."),
        }
    }
    bail!("Trop de fichiers portant le même nom.")
}

#[cfg(target_os = "android")]
#[path = "tree/android.rs"]
pub(crate) mod platform;

#[cfg(windows)]
pub(crate) mod platform {
    use super::*;
    use std::{
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
        ptr::null_mut,
    };
    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE},
        Storage::FileSystem::*,
        System::SystemServices::FILE_NAMED_STREAMS,
    };

    pub fn configure(opts: &mut fs::OpenOptions, part: bool) {
        // Ne pas suivre le dernier composant, bloquer changement et substitution
        // tant que le descripteur est utilisé pour le calcul ou le transfert.
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
            .share_mode(FILE_SHARE_READ);
        if part {
            opts.access_mode(GENERIC_READ | GENERIC_WRITE | DELETE);
        }
    }

    pub fn named_streams(file: &impl AsRawHandle) -> Result<bool> {
        let mut flags = 0;
        // SAFETY: descripteur vivant, sorties valides et paramètres optionnels nuls.
        unsafe {
            let handle = file.as_raw_handle();
            if GetVolumeInformationByHandleW(
                handle,
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                &mut flags,
                null_mut(),
                0,
            ) == 0
            {
                return Err(io::Error::last_os_error())
                    .context("Impossible de vérifier le volume de réception.");
            }
        }
        Ok(flags & FILE_NAMED_STREAMS != 0)
    }

    pub fn mark_internet(path: &Path) -> Result<()> {
        let mut zone = path.as_os_str().to_os_string();
        zone.push(":Zone.Identifier");
        fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n")
            .context("Impossible d’appliquer la marque Internet de Windows.")
    }

    pub fn protect(file: &impl AsRawHandle, path: &Path) -> Result<()> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: descripteur vivant et structure de sortie valide.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error())
                .context("Impossible de vérifier le fichier de reprise.");
        }
        ensure!(
            info.nNumberOfLinks == 1,
            "Le fichier temporaire est un lien physique."
        );
        if named_streams(file)? {
            mark_internet(path)?;
        }
        Ok(())
    }

    pub fn allocate(file: &fs::File, len: u64) -> io::Result<()> {
        let data = FILE_ALLOCATION_INFO {
            AllocationSize: len.try_into().map_err(|_| io::ErrorKind::InvalidInput)?,
        };
        // SAFETY: descripteur valide et structure initialisée pour la durée de l'appel.
        if unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileAllocationInfo,
                (&raw const data).cast(),
                size_of::<FILE_ALLOCATION_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn rename(file: &impl AsRawHandle, _src: &Path, dst: &Path) -> io::Result<()> {
        let path: Vec<u16> = std::path::absolute(dst)?
            .as_os_str()
            .encode_wide()
            .collect();
        let bytes = size_of::<FILE_RENAME_INFO>() + path.len() * 2;
        // Mémoire alignée pour FILE_RENAME_INFO et sa chaîne de taille variable.
        // Zéro => ReplaceIfExists = FALSE, RootDirectory = NULL.
        let mut buf = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: la structure est alignée et suivie d'au moins path.len() u16.
        // La copie ne chevauche pas son entrée, et le tampon vit jusqu'au retour.
        unsafe {
            (*info).FileNameLength = (path.len() * 2) as u32;
            let start = (&raw mut (*info).FileName).cast::<u16>();
            std::ptr::copy_nonoverlapping(path.as_ptr(), start, path.len());
            if SetFileInformationByHandle(
                file.as_raw_handle(),
                FileRenameInfo,
                info.cast(),
                bytes as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, split};

    const TOKEN: &str = "d595593afe0c47c4b8788a98bfddbcb0";

    fn offer(data: &[u8]) -> Meta {
        Meta {
            name: "À bientôt.txt".into(),
            size: data.len() as u64,
            hash: blake3::hash(data).to_hex().to_string(),
        }
    }

    #[test]
    fn reject_special_names_paths_and_invalid_metadata() {
        let mut m = offer(b"hello");
        assert!(validate(&draft(m.name.clone(), m.size).unwrap()).is_err());
        for bad in [
            "",
            ".",
            "..",
            ".\\file",
            "a/b",
            "\\\\x\\share\\virus",
            "C:test",
            "x:y",
            "LPT¹.txt",
            "COM9",
            "aux.dat",
            "NUL .txt",
            "CoN",
            "x.",
            "x ",
            "x?\n",
            ".FILIROH-private.Part",
            "document\u{202e}fdp.exe",
        ] {
            m.name = bad.into();
            assert!(validate(&m).is_err(), "{bad:?}");
        }
        m.name = "mon fichier (1).été".into();
        validate(&m).unwrap();
        m.hash.truncate(63);
        assert!(validate(&m).is_err());
        assert!(part_path(Path::new("."), "../etc").is_err());
    }

    #[tokio::test]
    async fn verified_block_and_prefetched_blocks_send_only_the_requested_suffix() -> Result<()> {
        let home = tempfile::tempdir()?;
        let source = home.path().join("essai.bin");
        for size in [0, BLOCK - 1, BLOCK, BLOCK + 1, 5 * BLOCK + 23] {
            let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            fs::write(&source, &data)?;
            let meta = prepare(&source, |_| {}).await?;
            assert_eq!(meta.hash, offer(&data).hash);
            for offset in [0, size / 2, size.saturating_sub(1), size] {
                let mut out = Vec::new();
                let pos = (offset as u64).to_be_bytes();
                serve(&source, &meta, &mut out, &mut pos.as_slice(), |_| {}).await?;
                assert_eq!(out[0], 1);
                assert_eq!(out[1..], data[offset..]);
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_refused_request_keeps_the_locked_prefix_for_next_attempt() -> Result<()> {
        let home = tempfile::tempdir()?;
        let part = part_path(home.path(), TOKEN)?;
        let meta = offer(b"abcdef");
        fs::write(&part, b"abc")?;
        let result = download_from(
            home.path(),
            TOKEN,
            &meta,
            |offset| {
                assert_eq!(offset, 3);
                #[cfg(windows)]
                assert!(fs::write(&part, b"changed").is_err());
                #[cfg(target_os = "android")]
                assert!(open_file(&part, true).is_err());
                async { Err::<&[u8], _>(anyhow::anyhow!("Refus")) }
            },
            |_| {},
        )
        .await;
        assert_eq!(result.unwrap_err().to_string(), "Refus");
        assert_eq!(fs::read(&part)?, b"abc");
        assert!(!home.path().join(&meta.name).exists());
        Ok(())
    }

    #[tokio::test]
    async fn resume_and_publish_without_replacing_an_existing_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("À bientôt.txt");
        let data = vec![37; 2 * BLOCK + 333];
        fs::write(&src, &data)?;
        let meta = prepare(&src, |_| {}).await?;
        assert_eq!(meta.hash, offer(&data).hash);
        let part = part_path(dir.path(), TOKEN)?;
        fs::write(&part, &data[..12345])?;
        assert_eq!(partial_size(dir.path(), TOKEN), 12345);
        let (a, b) = duplex(16384);
        let (mut ar, mut aw) = split(a);
        let (mut br, mut bw) = split(b);
        let sent = std::cell::RefCell::new(Vec::new());
        let received = std::cell::RefCell::new(Vec::new());
        let ((), dst) = tokio::try_join!(
            serve(&src, &meta, &mut aw, &mut ar, |p| sent.borrow_mut().push(p)),
            download(dir.path(), TOKEN, &meta, &mut bw, &mut br, |p| received
                .borrow_mut()
                .push(p)),
        )?;
        for positions in [sent.into_inner(), received.into_inner()] {
            // Jauge initiale puis nouvelle origine temporelle au premier octet utile.
            assert!(positions.starts_with(&[12345, 12345]));
            assert_eq!(positions.last(), Some(&meta.size));
            let payload: u64 = positions.windows(2).map(|p| p[1] - p[0]).sum();
            assert_eq!(payload, meta.size - 12345);
        }
        assert_eq!(dst.file_name().unwrap(), "À bientôt (1).txt");
        assert_eq!(fs::read(&dst)?, data);
        assert_eq!(fs::read(&src)?, data);
        assert!(!part.exists());
        #[cfg(windows)]
        assert!(
            fs::read_to_string(format!("{}:Zone.Identifier", dst.display()))?.contains("ZoneId=3")
        );
        Ok(())
    }

    #[tokio::test]
    async fn reject_changed_source_of_same_length_before_sending() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("fichier.txt");
        fs::write(&src, b"private")?;
        let mut output = Vec::new();
        assert!(
            serve(
                &src,
                &offer(b"offered"),
                &mut output,
                &mut &[0u8; 8][..],
                |_| {}
            )
            .await
            .is_err()
        );
        assert_eq!(output, [2]);
        Ok(())
    }

    #[tokio::test]
    async fn short_overlong_and_corrupt_streams_never_publish() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        let part = part_path(dir, TOKEN)?;
        let m = offer(b"abc");
        for (resp, offset, expected) in [
            (&b"\x00\x01a"[..], 0_u64, b"a".as_slice()),
            (&b"\x01bcd"[..], 1, b"a".as_slice()),
            (&b"\x01zz"[..], 1, b"".as_slice()),
        ] {
            let mut tx = Vec::new();
            assert!(
                download(dir, TOKEN, &m, &mut tx, &mut &resp[..], |_| {})
                    .await
                    .is_err()
            );
            assert_eq!(tx, offset.to_be_bytes());
            assert_eq!(fs::read(&part)?, expected);
            assert!(!dir.join(&m.name).exists());
        }
        discard(dir, TOKEN)?;
        discard(dir, TOKEN)?;
        assert!(!part.exists());
        let dst = download(
            dir,
            TOKEN,
            &offer(b""),
            &mut Vec::new(),
            &mut &[1u8][..],
            |_| {},
        )
        .await?;
        assert_eq!(fs::metadata(dst)?.len(), 0);
        Ok(())
    }

    #[tokio::test]
    async fn save_small_fragments_during_a_stall_then_finish_without_losing_bytes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let meta = offer(b"abcdefghi");
        let (mut peer, mut rx) = duplex(16);
        peer.write_all(b"\x01abc").await?;
        let mut tx = Vec::new();
        let receive = download(dir.path(), TOKEN, &meta, &mut tx, &mut rx, |_| {});
        tokio::pin!(receive);
        let prefix_saved = async {
            while partial_size(dir.path(), TOKEN) != 3 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::select! {
            result = &mut receive => panic!("Fin prématurée du transfert : {result:?}"),
            result = timeout(Duration::from_secs(3), prefix_saved) => result?,
        }
        assert!(!dir.path().join(&meta.name).exists());
        peer.write_all(b"defghi").await?;
        peer.shutdown().await?;
        assert_eq!(fs::read(receive.await?)?, b"abcdefghi");
        Ok(())
    }

    #[tokio::test]
    async fn refuse_link_as_partial_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("ne pas toucher");
        fs::write(&path, b"x")?;
        #[cfg(windows)]
        fs::hard_link(&path, part_path(dir.path(), TOKEN)?)?;
        #[cfg(target_os = "android")]
        std::os::unix::fs::symlink(&path, part_path(dir.path(), TOKEN)?)?;
        let mut output = Vec::new();
        assert!(
            download(
                dir.path(),
                TOKEN,
                &offer(b"xy"),
                &mut output,
                &mut &b"\x01y"[..],
                |_| {}
            )
            .await
            .is_err()
        );
        assert!(output.is_empty());
        assert_eq!(fs::read(path)?, b"x");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_transfers_preserve_both_files_with_the_same_name() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let start = std::sync::Arc::new(tokio::sync::Barrier::new(2));
        let receive = |token: &'static str, byte| {
            let folder = dir.path().to_owned();
            let start = start.clone();
            tokio::spawn(async move {
                start.wait().await;
                let bytes = [1u8, byte];
                download(
                    &folder,
                    token,
                    &offer(&[byte]),
                    &mut Vec::new(),
                    &mut &bytes[..],
                    |_| {},
                )
                .await
            })
        };
        let (first, second) = tokio::try_join!(
            receive(TOKEN, 7),
            receive("af6b66e9c12343a1984b125cf16830f4", 9),
        )?;
        assert_eq!(fs::read(first?)?, [7]);
        assert_eq!(fs::read(second?)?, [9]);
        Ok(())
    }

    #[tokio::test]
    async fn reject_extra_request_bytes_or_resume_beyond_end() {
        let meta = offer(b"abc");
        for mut request in [&[0; 9][..], &4_u64.to_be_bytes()[..]] {
            let mut answer = Vec::new();
            let error = serve(
                Path::new("unused"),
                &meta,
                &mut answer,
                &mut request,
                |_| {},
            )
            .await
            .unwrap_err();
            assert!(error.to_string().contains("reprise"));
            assert!(answer.is_empty());
        }
    }

    #[tokio::test]
    async fn cancellation_before_fin_never_publishes_and_allows_discard() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let data = vec![7; BLOCK];
        let meta = offer(&data);
        let (mut peer, mut rx) = duplex(BLOCK + 1);
        peer.write_u8(1).await?;
        peer.write_all(&data).await?;
        let ready = tokio::sync::Notify::new();
        let mut tx = Vec::new();
        tokio::select! {
            result = download(dir.path(), TOKEN, &meta, &mut tx, &mut rx, |done| {
                if done == meta.size { ready.notify_one(); }
            }) => panic!("Fin prématurée du transfert : {result:?}"),
            _ = ready.notified() => (),
        }
        assert!(!dir.path().join(&meta.name).exists());
        discard(dir.path(), TOKEN)?;
        assert!(!part_path(dir.path(), TOKEN)?.exists());
        Ok(())
    }
}
