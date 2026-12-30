//! Mesures locales de réception et de transfert. Le dossier temporaire
//! ne contient que les données synthétiques générées ici.
use anyhow::Result;
use std::{
    fs,
    path::Path,
    pin::Pin,
    task::{Context, Poll},
    time::Instant,
};
use tokio::io::{AsyncRead, ReadBuf, duplex, split};

#[allow(dead_code)]
#[path = "../src/archives.rs"]
mod archives;
#[allow(dead_code)]
#[path = "../src/files.rs"]
mod files;
#[allow(dead_code)]
#[path = "../src/tree.rs"]
mod tree;

#[cfg(test)]
fn uid() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

struct Frags<'a> {
    rem: &'a [u8],
    max: usize,
    code: bool,
}
impl AsyncRead for Frags<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.code {
            buf.put_slice(&[1]);
            self.code = false;
        } else {
            let n = self.rem.len().min(buf.remaining()).min(self.max);
            buf.put_slice(&self.rem[..n]);
            self.rem = &self.rem[n..];
        }
        Poll::Ready(Ok(()))
    }
}
async fn measure(dir: &Path, content: &[u8], hash: &str, task: usize) -> Result<f64> {
    const TOKEN: &str = "15983940562351928740138570136621";
    let src = dir.join("essai.bin");
    let meta = files::Meta {
        name: "sortie.bin".into(),
        size: content.len() as u64,
        hash: hash.to_owned(),
    };
    let started = Instant::now();
    let path = match task {
        1..=3 => {
            let mut frag = Frags {
                rem: content,
                max: [0, 1360, 16 * 1024, 256 * 1024][task],
                code: true,
            };
            let mut ack = Vec::new();
            let path = files::download(dir, TOKEN, &meta, &mut ack, &mut frag, |_| {}).await?;
            assert_eq!(ack, 0u64.to_be_bytes());
            assert!(frag.rem.is_empty());
            path
        }
        4..=6 => {
            let cap = [8, 32, 256][task - 4] * 1024;
            let (a, b) = duplex(cap);
            let (mut ar, mut aw) = split(a);
            let (mut br, mut bw) = split(b);
            let ((), path) = tokio::try_join!(
                files::serve(&src, &meta, &mut aw, &mut ar, |_| {}),
                files::download(dir, TOKEN, &meta, &mut bw, &mut br, |_| {}),
            )?;
            path
        }
        _ => unreachable!(),
    };
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    {
        assert_eq!(fs::read(&path)?.as_slice(), content);
        fs::remove_file(path)?;
    }
    Ok(elapsed)
}
// Mesure côté émetteur uniquement. Les données, l'index et le statut sont
// vérifiés après chaque service, hors du chronomètre.
async fn small_files() -> Result<()> {
    println!("fichiers,octets,essai,service_us");
    for (count, size) in [
        (512usize, 1024usize),
        (1024, 1024),
        (128, 16384),
        (1024, 4096),
        (2048, 1024),
    ] {
        let home = tempfile::tempdir()?;
        let root = home.path().join("Source");
        fs::create_dir(&root)?;
        let mut expected = Vec::with_capacity(count * size);
        for i in 0..count {
            let mut item = vec![i as u8; size];
            item[..8].copy_from_slice(&(i as u64).to_le_bytes());
            fs::write(root.join(format!("{i:05}.bin")), &item)?;
            expected.extend(item);
        }
        let meta = files::prepare_selection(&root, true, |_| {}).await?;
        let mut output = Vec::with_capacity(meta.size as usize + 1);
        for rep in 0..=8 {
            output.clear();
            let start = Instant::now();
            files::serve(&root, &meta, &mut output, &mut &[0u8; 8][..], |_| {}).await?;
            let elapsed = start.elapsed().as_micros();
            assert_eq!(output.len(), meta.size as usize + 1);
            assert_eq!(output[0], 1);
            let end = 5 + u32::from_be_bytes(output[1..5].try_into()?) as usize;
            assert_eq!(
                format!("tree1:{}", blake3::hash(&output[1..end]).to_hex()),
                meta.hash
            );
            assert_eq!(output[end..], expected);
            if rep != 0 {
                println!("{count},{size},{rep},{elapsed}");
            }
        }
    }
    Ok(())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--dossiers") {
        return small_files().await;
    }
    let dir = tempfile::tempdir()?;
    let size = 8;
    let mut val = 374827401u32;
    let data: Vec<_> = (0..size * 1024 * 1024 + 57)
        .map(|_| {
            val = val.wrapping_mul(1664525).wrapping_add(1013904223);
            (val >> 24) as u8
        })
        .collect();
    let hash = blake3::hash(&data).to_hex().to_string();
    fs::write(dir.path().join("essai.bin"), &data)?;
    println!("essai,mediane_ms");
    for (index, name) in [
        "reception_1360",
        "reception_16K",
        "reception_256K",
        "duplex_8K",
        "duplex_32K",
        "duplex_256K",
    ]
    .iter()
    .enumerate()
    {
        let mut times = vec![];
        for i in 0..=6 {
            let ms = measure(dir.path(), &data, &hash, index + 1).await?;
            if i > 0 {
                times.push(ms);
            }
        }
        times.sort_by(f64::total_cmp);
        println!("{name},{:.2}", (times[2] + times[3]) / 2.);
    }
    Ok(())
}
