//! Raw provider output, one compressed file per thread.
//!
//! The file is a series of gzip members, each a complete chunk of lines, appended with a
//! single write. A kill between chunks leaves a valid file; a kill inside a write leaves a
//! cut last member, and `read` still returns everything before the cut. Lines still in the
//! buffer when the app is killed are lost, so the engine flushes at the end of every turn.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;

use super::logs_dir;
use crate::error::{Error, Result};
use crate::model::ThreadId;

const CHUNK: usize = 16 * 1024;
const MASK: &str = "***";

/// Appends lines for one thread. Not `Debug`: it holds the secrets it hides.
pub struct RawLog {
    file: Option<File>,
    buf: Vec<u8>,
    secrets: Vec<String>,
}

pub(super) fn log_path(data_dir: &Path, thread: &ThreadId) -> PathBuf {
    let name: String = thread
        .0
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    logs_dir(data_dir).join(format!("{name}.log.gz"))
}

impl RawLog {
    pub async fn open(data_dir: &Path, thread: &ThreadId) -> Result<Self> {
        let path = log_path(data_dir, thread);
        let file = blocking(move || {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            Ok(OpenOptions::new().create(true).append(true).open(path)?)
        })
        .await?;
        Ok(Self {
            file: Some(file),
            buf: Vec::new(),
            secrets: Vec::new(),
        })
    }

    /// Replaces `secret` with `***` in everything appended from now on. Redacting keys the
    /// provider might echo is the caller's duty; this only makes it one call.
    #[must_use]
    pub fn redact(mut self, secret: &str) -> Self {
        if !secret.is_empty() {
            self.secrets.push(secret.to_owned());
        }
        self
    }

    pub async fn append(&mut self, line: &str) -> Result<()> {
        let mut line = std::borrow::Cow::Borrowed(line);
        for secret in &self.secrets {
            if line.contains(secret.as_str()) {
                line = line.replace(secret.as_str(), MASK).into();
            }
        }
        self.buf.extend_from_slice(line.as_bytes());
        self.buf.push(b'\n');
        if self.buf.len() >= CHUNK {
            self.flush().await?;
        }
        Ok(())
    }

    /// Writes the buffered lines as one new gzip member.
    pub async fn flush(&mut self) -> Result<()> {
        let Some(mut file) = self.file.take().filter(|_| !self.buf.is_empty()) else {
            return Ok(());
        };
        let data = std::mem::take(&mut self.buf);
        let (file, written) = tokio::task::spawn_blocking(move || {
            let written = write_member(&mut file, &data);
            (file, written)
        })
        .await
        .map_err(|e| Error::Invalid(e.to_string()))?;
        self.file = Some(file);
        written
    }

    /// Everything readable in a thread's log, empty when it has none.
    pub async fn read(data_dir: &Path, thread: &ThreadId) -> Result<String> {
        let path = log_path(data_dir, thread);
        blocking(move || {
            let file = match File::open(path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
                Err(e) => return Err(e.into()),
            };
            let mut out = Vec::new();
            // A cut last member is an error after the good bytes were already read.
            if let Err(e) = MultiGzDecoder::new(file).read_to_end(&mut out) {
                tracing::warn!(error = %e, "raw log ends in a damaged chunk");
            }
            Ok(String::from_utf8_lossy(&out).into_owned())
        })
        .await
    }
}

impl Drop for RawLog {
    /// Last chance for lines still buffered. Small and rare, so it is written in place.
    fn drop(&mut self) {
        if let (Some(file), false) = (self.file.as_mut(), self.buf.is_empty())
            && let Err(e) = write_member(file, &self.buf)
        {
            tracing::warn!(error = %e, "could not write the last raw log lines");
        }
    }
}

fn write_member(file: &mut File, data: &[u8]) -> Result<()> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(data)?;
    file.write_all(&gz.finish()?)?;
    Ok(())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Invalid(e.to_string()))?
}

/// Deletes log files not written for `max_age`. Returns how many went.
pub(super) fn prune_logs(dir: &Path, max_age: Duration, now: SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            let age = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok());
            age.is_some_and(|a| a > max_age)
        })
        .filter(|e| {
            std::fs::remove_file(e.path())
                .inspect_err(|err| tracing::warn!(error = %err, "could not delete an old raw log"))
                .is_ok()
        })
        .count()
}
