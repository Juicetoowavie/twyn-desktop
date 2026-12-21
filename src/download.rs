//! Verified, resumable downloads for the engine and models.
use anyhow::{Context, Result, bail};
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path, time::Duration};
use tokio::{io::AsyncWriteExt, sync::mpsc::UnboundedSender};

/// How far along a stage of setup is: "Downloading the model", 40 of 100.
#[derive(Debug, Clone)]
pub struct Step {
    pub stage: &'static str,
    pub done: u64,
    pub total: u64,
}
pub type Progress = UnboundedSender<Step>;

/// Download `url` to `dest`, resuming a partial file, and accept it only if the SHA-256 matches.
pub async fn fetch(
    http: &Client,
    url: &str,
    sha256: &str,
    dest: &Path,
    stage: &'static str,
    progress: &Progress,
) -> Result<()> {
    crate::lockdown::online(transfer(http, url, sha256, dest, stage, progress)).await?
}

async fn transfer(
    http: &Client,
    url: &str,
    sha256: &str,
    dest: &Path,
    stage: &'static str,
    progress: &Progress,
) -> Result<()> {
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let part = dest.with_extension("part");
    let mut hasher = Sha256::new();
    let mut have = 0u64;
    if let Ok(mut f) = std::fs::File::open(&part) {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            have += n as u64;
        }
    }
    let mut req = http.get(url).timeout(Duration::from_secs(24 * 3600));
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    crate::lockdown::require_online()?;
    let mut reply = req
        .send()
        .await
        .with_context(|| format!("Can't download {url}"))?;
    if have > 0 && reply.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // A stale .part can be longer than the file the server has: ask again from the start.
        have = 0;
        hasher = Sha256::new();
        crate::lockdown::require_online()?;
        reply = http
            .get(url)
            .timeout(Duration::from_secs(24 * 3600))
            .send()
            .await
            .with_context(|| format!("Can't download {url}"))?;
    } else if have > 0 && reply.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        // Server ignored the resume request: start over.
        have = 0;
        hasher = Sha256::new();
    }
    if !reply.status().is_success() {
        bail!("Download failed: HTTP {} for {url}", reply.status());
    }
    let total = have + reply.content_length().unwrap_or(0);
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(have > 0)
        .truncate(have == 0)
        .open(&part)
        .await?;
    let mut done = have;
    while let Some(chunk) = reply
        .chunk()
        .await
        .context("Download interrupted; it will resume next time")?
    {
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        let _ = progress.send(Step { stage, done, total });
    }
    file.flush().await?;
    drop(file);
    let got = format!("{:x}", hasher.finalize());
    if !got.eq_ignore_ascii_case(sha256) {
        let _ = tokio::fs::remove_file(&part).await;
        bail!("Downloaded file failed its integrity check; it will be downloaded again");
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}
