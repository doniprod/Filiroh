//! Le flux reste compatible avec 0.6.0. Les quatre premiers octets
//! déterminent la fin de l'index. Le reste est écrit directement par fichier.
use super::{
    Entry, Meta, files, legacy, read_index,
    stage::{self, Stage},
};
use crate::archives;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::io::AsyncRead;

struct Receiver {
    part: PathBuf,
    meta: Meta,
    header: u64,
    entries: Vec<Entry>,
    current: Option<File>,
    stage: Option<Stage>,
    // Libérer les pièces avant l'index, qui verrouille la reprise.
    index: File,
    _parents: Vec<File>,
    item: usize,
    offset: u64,
    done: u64,
}

impl Receiver {
    fn open(part: PathBuf, meta: Meta, cancelled: &impl Fn() -> bool) -> Result<Self> {
        let parents = archives::guard_parents(&part)?;
        ensure!(!cancelled(), "Réception interrompue.");
        let index = stage::lock_index(&part, true)?;
        let done = index.metadata()?.len();
        ensure!(
            done <= meta.size,
            "La réception précédente dépasse la taille du dossier."
        );
        let mut r = Self {
            part,
            index,
            _parents: parents,
            meta,
            header: 4,
            stage: None,
            entries: Vec::new(),
            current: None,
            item: 0,
            offset: 0,
            done,
        };
        if done >= 4 {
            r.inspect_header(cancelled)?;
        }
        Ok(r)
    }

    fn inspect_header(&mut self, cancelled: &impl Fn() -> bool) -> Result<()> {
        self.index.rewind()?;
        let mut len = [0; 4];
        self.index.read_exact(&mut len)?;
        self.header = 4 + u64::from(u32::from_be_bytes(len));
        if !(6..=super::MAX_HEADER as u64).contains(&self.header) || self.header > self.meta.size {
            self.index.set_len(0)?;
            bail!("Taille d’index de dossier incorrecte.");
        }
        if self.done < self.header {
            return Ok(());
        }
        self.index.rewind()?;
        self.entries = read_index(&mut self.index, &self.meta).inspect_err(|_| {
            let _ = self.index.set_len(0);
        })?;
        #[cfg(target_os = "android")]
        {
            // Vérifier dès l'index que chaque chemin tiendra pendant le
            // classement et après publication, même avec le suffixe « (9999) ».
            let ready = self.part.with_extension("tree.part").join("ready");
            let parent = self
                .part
                .parent()
                .context("Dossier de réception incorrect.")?;
            let name_len = (self.meta.name.len() + 7).min(libc::NAME_MAX as usize);
            let prefix = ready
                .as_os_str()
                .len()
                .max(parent.as_os_str().len() + 1 + name_len);
            if self
                .entries
                .iter()
                .any(|e| prefix + 1 + e.path.len() >= libc::PATH_MAX as usize)
            {
                self.index.set_len(0)?;
                bail!("Un chemin du dossier est trop long pour le stockage Android.");
            }
        }
        self.index.sync_all()?;
        let mut stage = Stage::open(&self.part, &self.meta)?;
        stage.recover(&self.entries)?;
        if self.done > self.header {
            // Les versions antérieures conservaient aussi les données dans .part.
            // Le suffixe est converti en place, avec une place de travail bornée.
            stage.clear_parts(&self.entries)?;
            legacy::migrate(
                &mut self.index,
                &stage.parts,
                &self.entries,
                self.header,
                cancelled,
            )?;
        }
        self.offset = stage.prefix(&self.entries)?;
        self.done = self.header + self.offset;
        stage.checkpoint(self.done)?;
        self.stage = Some(stage);
        Ok(())
    }

    fn push(&mut self, mut bytes: &[u8], cancelled: &impl Fn() -> bool) -> Result<()> {
        while !bytes.is_empty() {
            ensure!(!cancelled(), "Réception interrompue.");
            let Some(stage) = &mut self.stage else {
                let n = bytes.len().min((self.header - self.done) as usize);
                self.index.seek(SeekFrom::Start(self.done))?;
                self.index.write_all(&bytes[..n])?;
                self.done += n as u64;
                bytes = &bytes[n..];
                if self.done == self.header {
                    self.inspect_header(cancelled)?;
                }
                continue;
            };
            let entry = self
                .entries
                .get(self.item)
                .context("Données supplémentaires dans le dossier.")?;
            let size = entry.size.unwrap_or_default();
            if self.offset >= size {
                self.offset -= size;
                self.item += 1;
                continue;
            }
            if self.current.is_none() {
                self.current = Some(stage.writer(self.item, self.offset)?);
            }
            let n = (size - self.offset).min(bytes.len() as u64) as usize;
            self.current
                .as_mut()
                .unwrap()
                .write_all(&bytes[..n])
                .context("Écriture impossible. Vérifiez l’espace disponible.")?;
            bytes = &bytes[n..];
            self.done += n as u64;
            self.offset += n as u64;
            if self.offset == size {
                stage.completed(self.item, size, self.current.take().unwrap());
                self.offset = 0;
                self.item += 1;
            }
        }
        Ok(())
    }

    fn checkpoint(&mut self) -> Result<()> {
        if let Some(stage) = &mut self.stage {
            stage.checkpoint(self.done)?;
        }
        Ok(())
    }

    fn finish(mut self, cancelled: impl Fn() -> bool) -> Result<Self> {
        ensure!(
            self.done == self.meta.size,
            "Le dossier reçu est incomplet."
        );
        self.current.take();
        self.checkpoint()?;
        let stage = self.stage.as_mut().context("Index de dossier absent.")?;
        if let Err(e) = stage.assemble(&self.entries, &cancelled) {
            // Une erreur d'intégrité ne doit pas laisser une reprise bloquée
            // sur les mêmes octets. Une pause conserve au contraire les pièces.
            if !cancelled() && e.downcast_ref::<std::io::Error>().is_none() {
                stage.recover(&self.entries)?;
                stage.clear_parts(&self.entries)?;
                self.stage.take().unwrap().remove()?;
                self.index.set_len(0)?;
            }
            return Err(e);
        }
        Ok(self)
    }

    async fn publish(self) -> Result<PathBuf> {
        let stage = self.stage.context("Réception de dossier incomplète.")?;
        // Windows peut refuser temporairement un renommage pendant que
        // l’Explorateur énumère le répertoire. Réessayer sans recopier.
        #[cfg(windows)]
        let mut delays = [10, 30, 90, 270].into_iter();
        #[cfg(windows)]
        let path = loop {
            match stage.publish(&self.part, &self.meta.name) {
                Ok(path) => break path,
                Err(e)
                    if e.downcast_ref::<std::io::Error>()
                        .is_some_and(|err| matches!(err.raw_os_error(), Some(5 | 32))) =>
                {
                    let Some(delay) = delays.next() else {
                        return Err(e);
                    };
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                Err(e) => return Err(e),
            }
        };
        #[cfg(target_os = "android")]
        let path = stage.publish(&self.part, &self.meta.name)?;
        // À partir du renommage, la réception est acquise. Les deux fichiers
        // administratifs ne contiennent aucun octet du contenu utilisateur.
        if stage.remove().is_ok() {
            drop(self.index);
            let _ = fs::remove_file(self.part);
        }
        Ok(path)
    }
}

pub(crate) async fn download<R: AsyncRead + Unpin, F: Future<Output = Result<R>>>(
    part: &Path,
    meta: &Meta,
    open: impl FnOnce(u64) -> F,
    progress: impl Fn(u64),
) -> Result<PathBuf> {
    let part = part.to_owned();
    let target = meta.clone();
    let ready = files::receive_into(meta.size, open, progress, move |input, cancel| {
        let cancelled = || cancel.is_closed();
        let mut receiver = Receiver::open(part, target, &cancelled)?;
        let mut checkpoint = receiver.done;
        let mut last = Instant::now();
        input
            .consume(receiver.done, |bytes| {
                receiver.push(bytes, &cancelled)?;
                if receiver.done - checkpoint >= 4 * 1024 * 1024
                    || last.elapsed() >= Duration::from_millis(100)
                {
                    receiver.checkpoint()?;
                    checkpoint = receiver.done;
                    last = Instant::now();
                }
                Ok(())
            })
            .inspect_err(|_| {
                let _ = receiver.checkpoint();
            })?;
        receiver.finish(cancelled)
    })
    .await?;
    // Seule la tâche non annulée publie, après le FIN et toutes les empreintes.
    ready.publish().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::manifest;
    use tempfile::tempdir;
    use tokio::io::AsyncWriteExt;

    const TOKEN: &str = "ef1f574708f24042bd7d9de564757814";
    fn fixture() -> Result<(Meta, Vec<u8>, usize)> {
        let mut contents = Vec::new();
        let mut entries = vec![Entry {
            path: "Photos".to_owned(),
            size: None,
            hash: String::new(),
        }];
        for (i, name) in ["Photos/a.jpg", "Photos/b.jpg", "c"].iter().enumerate() {
            let bytes = vec![42 + i as u8; files::BLOCK + 10 * i];
            entries.push(Entry {
                path: name.to_string(),
                size: Some(bytes.len() as u64),
                hash: blake3::hash(&bytes).to_hex().to_string(),
            });
            contents.extend(bytes);
        }
        let (mut stream, size, hash) = manifest(&entries)?;
        let head = stream.len();
        stream.extend(contents);
        Ok((
            Meta {
                name: "Album".into(),
                size,
                hash,
            },
            stream,
            head,
        ))
    }

    fn header(dir: &Path) -> PathBuf {
        dir.join(format!(".filiroh-{TOKEN}.part"))
    }

    #[tokio::test]
    async fn resume_includes_closed_and_held_pieces_and_restores_internet_mark() -> Result<()> {
        let home = tempdir()?;
        let dir = home.path();
        let entries = ["a", "b", "c"].map(|name| Entry {
            path: name.into(),
            size: Some(3),
            hash: blake3::hash(b"abc").to_hex().to_string(),
        });
        let (mut stream, size, hash) = manifest(&entries)?;
        let meta = Meta {
            name: "Lettres".into(),
            size,
            hash,
        };
        stream.extend_from_slice(b"abca");
        {
            let mut receiver = Receiver::open(header(dir), meta.clone(), &|| false)?;
            receiver.push(&stream, &|| false)?;
            receiver.checkpoint()?;
        }
        #[cfg(windows)]
        let first = header(dir)
            .with_extension("tree.part")
            .join("parts/00000.part");
        #[cfg(windows)]
        let mark = files::platform::named_streams(&File::open(&first)?)?;
        #[cfg(windows)]
        if mark {
            fs::remove_file(first.with_extension("part:Zone.Identifier"))?;
        }
        let mut tx = Vec::new();
        let mut bytes = &b"\x01bcabc"[..];
        let out = files::download(dir, TOKEN, &meta, &mut tx, &mut bytes, |_| {}).await?;
        assert_eq!(tx, (stream.len() as u64).to_be_bytes());
        for e in &entries {
            assert_eq!(fs::read(out.join(&e.path))?, b"abc");
            #[cfg(windows)]
            if mark {
                let mut zone = out.join(&e.path).into_os_string();
                zone.push(":Zone.Identifier");
                assert_eq!(fs::read(zone)?, b"[ZoneTransfer]\r\nZoneId=3\r\n");
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn staged_bytes_exist_once_and_resume_across_header_and_file_boundaries() -> Result<()> {
        let home = tempdir()?;
        let dir = home.path();
        let part = header(dir);
        let (meta, stream, head) = fixture()?;
        let mut offset = 0;
        for end in [
            2,
            head - 1,
            head,
            head + 91,
            head + files::BLOCK,
            stream.len() - 1,
        ] {
            let input = [&[1u8], &stream[offset..end]].concat();
            let mut tx = Vec::new();
            assert!(
                files::download(dir, TOKEN, &meta, &mut tx, &mut input.as_slice(), |_| {})
                    .await
                    .is_err()
            );
            assert_eq!(tx, (offset as u64).to_be_bytes());
            assert_eq!(files::partial_size(dir, TOKEN), end as u64);
            assert_eq!(part.metadata()?.len(), end.min(head) as u64);
            if end >= head {
                let root = part.with_extension("tree.part");
                let bytes = fs::read_dir(root.join("parts"))?
                    .map(|e| e.unwrap().metadata().unwrap().len())
                    .sum::<u64>();
                assert_eq!(bytes, (end - head) as u64);
                assert_eq!(root.join("state").metadata()?.len(), 56);
            }
            assert!(!dir.join("Album").exists());
            offset = end;
        }
        let input = [&[1u8], &stream[offset..]].concat();
        let mut tx = Vec::new();
        let out =
            files::download(dir, TOKEN, &meta, &mut tx, &mut input.as_slice(), |_| {}).await?;
        assert_eq!(tx, (offset as u64).to_be_bytes());
        assert_eq!(fs::read(out.join("c"))?, vec![44; files::BLOCK + 20]);
        assert_eq!(fs::read_dir(dir)?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn interrupted_assembly_resumes_with_only_fin_and_no_payload() -> Result<()> {
        let home = tempdir()?;
        let dir = home.path();
        let part = header(dir);
        let (meta, stream, _) = fixture()?;
        {
            let mut receiver = Receiver::open(part.clone(), meta.clone(), &|| false)?;
            receiver.push(&stream, &|| false)?;
            receiver.checkpoint()?;
            let stage = receiver.stage.as_mut().unwrap();
            let moved = part.with_extension("tree.part").join("ready/Photos/a.jpg");
            assert!(
                stage
                    .assemble(&receiver.entries, || moved.is_file())
                    .is_err()
            );
            assert!(moved.is_file());
            assert!(!dir.join("Album").exists());
        }
        let mut tx = Vec::new();
        let out =
            files::download(dir, TOKEN, &meta, &mut tx, &mut [1u8].as_slice(), |_| {}).await?;
        assert_eq!(tx, meta.size.to_be_bytes());
        assert_eq!(fs::read(out.join("Photos/a.jpg"))?, vec![42; files::BLOCK]);
        assert_eq!(
            fs::read(out.join("Photos/b.jpg"))?,
            vec![43; files::BLOCK + 10]
        );
        assert_eq!(fs::read_dir(dir)?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn cancellation_without_fin_keeps_no_published_files_and_allows_discard() -> Result<()> {
        let home = tempdir()?;
        let dir = home.path();
        let (meta, stream, _) = fixture()?;
        let (mut sender, mut rx) = tokio::io::duplex(stream.len() + 1);
        sender.write_u8(1).await?;
        sender.write_all(&stream).await?;
        let mut tx = Vec::new();
        let mut download = Box::pin(files::download(dir, TOKEN, &meta, &mut tx, &mut rx, |_| {}));
        tokio::select! {
            _ = &mut download=>bail!("Fin de transfert manquante ignorée."),
            _ = async {
                let last=header(dir).with_extension("tree.part").join("parts/00003.part");
                while !last.metadata().is_ok_and(|m| m.len()==(files::BLOCK+20) as u64){
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }=>(),
            _=tokio::time::sleep(Duration::from_secs(8))=>bail!("Écriture des pièces inachevée."),
        }
        drop(download);
        assert!(!dir.join("Album").exists());
        files::discard(dir, TOKEN)?;
        assert_eq!(fs::read_dir(dir)?.count(), 0);
        Ok(())
    }

    #[tokio::test]
    async fn resume_rejects_replaced_pieces_and_preserves_unrelated_data() -> Result<()> {
        let home = tempdir()?;
        let dir = home.path();
        let (meta, stream, head) = fixture()?;
        let prefix = [&[1u8], &stream[..head + 10]].concat();
        assert!(
            files::download(
                dir,
                TOKEN,
                &meta,
                &mut Vec::new(),
                &mut prefix.as_slice(),
                |_| {}
            )
            .await
            .is_err()
        );
        let target = dir.join("personnel");
        fs::write(&target, b"proteger !")?;
        let piece = header(dir)
            .with_extension("tree.part")
            .join("parts/00001.part");
        fs::remove_file(&piece)?;
        #[cfg(windows)]
        fs::hard_link(&target, &piece)?;
        #[cfg(target_os = "android")]
        std::os::unix::fs::symlink(&target, &piece)?;
        let next = [&[1u8], &stream[head + 10..]].concat();
        assert!(
            files::download(
                dir,
                TOKEN,
                &meta,
                &mut Vec::new(),
                &mut next.as_slice(),
                |_| {}
            )
            .await
            .is_err()
        );
        assert_eq!(fs::read(&target)?, b"proteger !");
        assert!(files::discard(dir, TOKEN).is_err());
        assert_eq!(fs::read(&target)?, b"proteger !");
        assert!(!dir.join("Album").exists());
        Ok(())
    }
}
