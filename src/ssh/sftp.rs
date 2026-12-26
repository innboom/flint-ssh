use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FilePermissions, OpenFlags};
use serde::Serialize;
use crate::events::EventSink;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::error::{AppError, PathRejection};
use crate::models::{
    FileContent, SftpEntry, TransferDirection, TransferProgress, TransferStatus,
    MAX_EDIT_FILE_BYTES,
};

const STREAM_CHUNK_SIZE: usize = 256 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// Concurrent `stat` requests issued while resolving symlinks in a directory listing.
const SYMLINK_STAT_CONCURRENCY: usize = 8;
/// Upper bound for removing a leftover file, so cancelling on a dead connection does not stall.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpDirListing {
    pub path: String,
    pub entries: Vec<SftpEntry>,
}

pub fn validate_filename(name: &str) -> Result<&str, AppError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err(AppError::InvalidPath(PathRejection::InvalidFilename(
            name.to_string(),
        )));
    }
    Ok(trimmed)
}

pub fn validate_remote_path(path: &str) -> Result<String, AppError> {
    if path.is_empty() || path.contains('\0') {
        return Err(AppError::InvalidPath(PathRejection::EmptyOrNulPath));
    }
    Ok(normalize_remote_path(path))
}

pub fn normalize_remote_path(path: &str) -> String {
    let is_abs = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if is_abs {
                    parts.pop();
                } else if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    if is_abs {
        if parts.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", parts.join("/"))
        }
    } else if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

pub fn join_remote_path(dir: &str, name: &str) -> Result<String, AppError> {
    let clean_name = validate_filename(name)?;
    let clean_dir = validate_remote_path(dir)?;
    if clean_dir == "/" {
        Ok(format!("/{clean_name}"))
    } else {
        Ok(format!("{clean_dir}/{clean_name}"))
    }
}

pub fn validate_local_path(path: &str) -> Result<PathBuf, AppError> {
    if path.is_empty() || path.contains('\0') {
        return Err(AppError::InvalidPath(PathRejection::EmptyOrNulPath));
    }
    Ok(PathBuf::from(path))
}

/// A remote path may only be deleted when it does not resolve to the filesystem root.
fn validate_deletable_path(path: &str) -> Result<String, AppError> {
    let valid = validate_remote_path(path)?;
    if valid == "/" {
        return Err(AppError::InvalidPath(PathRejection::DeleteRootRefused));
    }
    Ok(valid)
}

/// Validates and decodes raw bytes into editable text, rejecting oversized or
/// binary (NUL-containing) payloads and normalizing `\r\n` to `\n`.
pub(crate) fn decode_editable_bytes(path: String, bytes: Vec<u8>) -> Result<FileContent, AppError> {
    let size = bytes.len() as u64;
    if size > MAX_EDIT_FILE_BYTES {
        return Err(AppError::FileTooLargeToEdit {
            size,
            max_bytes: MAX_EDIT_FILE_BYTES,
        });
    }
    if bytes.contains(&0) {
        let name = path
            .split(['/', '\\'])
            .rfind(|s| !s.is_empty())
            .unwrap_or(&path)
            .to_string();
        return Err(AppError::BinaryFileNotEditable(name));
    }

    let has_crlf = bytes.windows(2).any(|w| w == b"\r\n");
    let line_ending = if has_crlf { "crlf" } else { "lf" }.to_string();

    let (raw_text, lossy_decoded) = match std::str::from_utf8(&bytes) {
        Ok(s) => (s.to_string(), false),
        Err(_) => (String::from_utf8_lossy(&bytes).into_owned(), true),
    };
    let content = if has_crlf {
        raw_text.replace("\r\n", "\n")
    } else {
        raw_text
    };

    Ok(FileContent {
        path,
        content,
        size,
        line_ending,
        lossy_decoded,
    })
}

/// Encodes normalized editor text back into UTF-8 bytes with the chosen line ending.
pub fn encode_editable_text(text: &str, line_ending: &str) -> Vec<u8> {
    let lf = if text.contains('\r') {
        std::borrow::Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    if line_ending.eq_ignore_ascii_case("crlf") {
        lf.replace('\n', "\r\n").into_bytes()
    } else {
        lf.into_owned().into_bytes()
    }
}

pub struct SftpHandle {
    session: Arc<SftpSession>,
}

impl SftpHandle {
    pub fn new(session: SftpSession) -> Self {
        Self {
            session: Arc::new(session),
        }
    }

    pub async fn canonicalize(&self, path: &str) -> Result<String, AppError> {
        let valid = validate_remote_path(path)?;
        self.session
            .canonicalize(valid)
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))
    }

    pub async fn list_dir(&self, path: &str) -> Result<SftpDirListing, AppError> {
        let resolved = self.canonicalize(path).await?;
        let read_dir = self
            .session
            .read_dir(resolved.clone())
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;

        let mut entries: Vec<SftpEntry> = read_dir
            .map(|entry| {
                let name = entry.file_name();
                let meta = entry.metadata();
                let full_path = if resolved == "/" {
                    format!("/{name}")
                } else {
                    format!("{resolved}/{name}")
                };

                SftpEntry {
                    name,
                    path: full_path,
                    is_dir: meta.is_dir(),
                    is_symlink: meta.is_symlink(),
                    size: meta.size.unwrap_or(0),
                    permissions: meta
                        .permissions
                        .map(|m| FilePermissions::from(m).to_string())
                        .unwrap_or_else(|| "---------".to_string()),
                    modified_ts: meta.mtime.map(u64::from),
                }
            })
            .collect();

        self.resolve_symlinks(&mut entries).await;

        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });

        Ok(SftpDirListing {
            path: resolved,
            entries,
        })
    }

    /// Directory entries carry the attributes of the link itself, so a symlink
    /// to a directory reports as a file. Resolve each symlink to its target so
    /// it can be navigated and rendered with the right type.
    async fn resolve_symlinks(&self, entries: &mut [SftpEntry]) {
        let semaphore = Arc::new(Semaphore::new(SYMLINK_STAT_CONCURRENCY));
        let mut pending = tokio::task::JoinSet::new();

        for (index, entry) in entries.iter().enumerate() {
            if !entry.is_symlink {
                continue;
            }
            let permit = Arc::clone(&semaphore).acquire_owned();
            let session = Arc::clone(&self.session);
            let path = entry.path.clone();
            pending.spawn(async move {
                // The semaphore is never closed, so this only fails if the task is aborted
                let Ok(_permit) = permit.await else {
                    return (index, None);
                };
                (index, session.metadata(path).await.ok())
            });
        }

        while let Some(joined) = pending.join_next().await {
            if let Ok((index, Some(target))) = joined {
                let entry = &mut entries[index];
                entry.is_dir = target.is_dir();
                entry.size = target.size.unwrap_or(0);
                entry.modified_ts = target.mtime.map(u64::from);
            }
        }
    }

    pub async fn mkdir(&self, parent_dir: &str, folder_name: &str) -> Result<String, AppError> {
        let target = join_remote_path(parent_dir, folder_name)?;
        self.session
            .create_dir(target.clone())
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;
        Ok(target)
    }

    pub async fn rename(&self, old_path: &str, new_name: &str) -> Result<String, AppError> {
        let valid_old = validate_remote_path(old_path)?;
        let clean_name = validate_filename(new_name)?;
        let parent = Path::new(&valid_old)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("/");
        let new_path = if parent == "/" || parent.is_empty() {
            format!("/{clean_name}")
        } else {
            format!("{parent}/{clean_name}")
        };

        self.session
            .rename(valid_old, new_path.clone())
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;
        Ok(new_path)
    }

    pub async fn delete(&self, path: &str, is_dir: bool) -> Result<(), AppError> {
        let valid = validate_deletable_path(path)?;
        if is_dir {
            self.session
                .remove_dir(valid)
                .await
                .map_err(|e| AppError::Sftp(e.to_string()))
        } else {
            self.session
                .remove_file(valid)
                .await
                .map_err(|e| AppError::Sftp(e.to_string()))
        }
    }

    pub async fn create_file(
        &self,
        parent_dir: &str,
        file_name: &str,
    ) -> Result<String, AppError> {
        let target = join_remote_path(parent_dir, file_name)?;
        if self.session.metadata(target.clone()).await.is_ok() {
            return Err(AppError::FileExists(target));
        }
        let remote_file = self
            .session
            .open_with_flags(
                target.clone(),
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
            )
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;
        remote_file
            .close()
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;
        Ok(target)
    }

    pub async fn read_text_file(&self, remote_path: &str) -> Result<FileContent, AppError> {
        let valid = validate_remote_path(remote_path)?;
        let meta = self
            .session
            .metadata(valid.clone())
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;
        if meta.is_dir() {
            return Err(AppError::IsDirectory(valid));
        }
        if let Some(size) = meta.size {
            if size > MAX_EDIT_FILE_BYTES {
                return Err(AppError::FileTooLargeToEdit {
                    size,
                    max_bytes: MAX_EDIT_FILE_BYTES,
                });
            }
        }

        let mut remote_file = self
            .session
            .open(valid.clone())
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;

        let cap = (MAX_EDIT_FILE_BYTES as usize) + 1;
        let initial_cap = meta.size.unwrap_or(4096).min(MAX_EDIT_FILE_BYTES) as usize;
        let mut bytes = Vec::with_capacity(initial_cap);
        let mut buf = vec![0u8; 64 * 1024];

        let read_res: Result<(), AppError> = loop {
            match remote_file.read(&mut buf).await {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    let take = n.min(cap.saturating_sub(bytes.len()));
                    bytes.extend_from_slice(&buf[..take]);
                    if bytes.len() > MAX_EDIT_FILE_BYTES as usize {
                        break Err(AppError::FileTooLargeToEdit {
                            size: meta.size.unwrap_or(bytes.len() as u64).max(bytes.len() as u64),
                            max_bytes: MAX_EDIT_FILE_BYTES,
                        });
                    }
                }
                Err(e) => break Err(AppError::Sftp(e.to_string())),
            }
        };
        let _ = remote_file.close().await;
        read_res?;

        decode_editable_bytes(valid, bytes)
    }

    pub async fn write_text_file(&self, remote_path: &str, data: &[u8]) -> Result<(), AppError> {
        let valid = validate_remote_path(remote_path)?;
        let mut remote_file = self
            .session
            .open_with_flags(
                valid,
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
            )
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;

        for chunk in data.chunks(STREAM_CHUNK_SIZE) {
            if let Err(e) = remote_file.write_all(chunk).await {
                let _ = remote_file.close().await;
                return Err(AppError::Sftp(e.to_string()));
            }
        }
        remote_file
            .close()
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;
        Ok(())
    }

    /// Streams a local file into `remote_dir`. An existing remote file is only
    /// replaced when `overwrite` is set; otherwise the caller gets `FileExists`
    /// and can ask the user before retrying.
    pub async fn upload_file(
        &self,
        local_path: &str,
        remote_dir: &str,
        overwrite: bool,
        transfer_id: String,
        cancel_token: CancellationToken,
        on_progress: EventSink<TransferProgress>,
    ) -> Result<(), AppError> {
        let local = validate_local_path(local_path)?;
        let raw_name = local
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(PathRejection::InvalidLocalFilename)?;
        let file_name = validate_filename(raw_name)?.to_string();
        let remote_path = join_remote_path(remote_dir, &file_name)?;

        let mut local_file = tokio::fs::File::open(&local).await?;
        let local_meta = local_file.metadata().await?;
        if local_meta.is_dir() {
            return Err(AppError::IsDirectory(file_name));
        }
        let total_bytes = local_meta.len();

        // Never clobber an existing remote file unless the caller confirmed the overwrite
        let preexisting = self
            .session
            .metadata(remote_path.clone())
            .await
            .is_ok();
        if preexisting && !overwrite {
            return Err(AppError::FileExists(remote_path));
        }

        let mut remote_file = self
            .session
            .open_with_flags(
                remote_path.clone(),
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
            )
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;

        let progress = ProgressReporter {
            channel: &on_progress,
            transfer_id: &transfer_id,
            direction: TransferDirection::Upload,
            file_name: &file_name,
            total_bytes,
        };
        progress.emit(0, 0.0, TransferStatus::Running, None);

        let started = Instant::now();
        let mut last_emit = started;
        let mut transferred: u64 = 0;
        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];

        let outcome = loop {
            let read = tokio::select! {
                _ = cancel_token.cancelled() => break Err(TransferAbort::Cancelled),
                res = local_file.read(&mut buf) => res,
            };
            let n = match read {
                Ok(0) => break Ok(()),
                Ok(n) => n,
                Err(e) => break Err(TransferAbort::failed(e.to_string(), AppError::Io(e))),
            };

            let written = tokio::select! {
                _ = cancel_token.cancelled() => break Err(TransferAbort::Cancelled),
                res = remote_file.write_all(&buf[..n]) => res,
            };
            if let Err(e) = written {
                break Err(TransferAbort::failed(
                    e.to_string(),
                    AppError::Sftp(e.to_string()),
                ));
            }

            transferred += n as u64;
            if last_emit.elapsed() >= PROGRESS_INTERVAL {
                progress.running(transferred, started.elapsed());
                last_emit = Instant::now();
            }
        };

        // Closing flushes the buffered data, so a failed close means an incomplete file
        let outcome = match outcome {
            Ok(()) => remote_file.close().await.map_err(|e| {
                TransferAbort::failed(e.to_string(), AppError::Sftp(e.to_string()))
            }),
            Err(abort) => {
                let _ = remote_file.close().await;
                Err(abort)
            }
        };

        // Report before cleaning up: the UI should not wait on a request that may stall
        progress.final_state(transferred, started.elapsed(), &outcome);
        if outcome.is_err() && !preexisting {
            // Only remove what this transfer created. An overwritten file was
            // truncated the moment it was opened, so its partial copy is kept.
            self.discard_partial_upload(&remote_path).await;
        }
        outcome.map_err(TransferAbort::into_error)
    }

    /// Streams a remote file to a local path chosen through the OS save dialog,
    /// which already confirms replacement of an existing file.
    pub async fn download_file(
        &self,
        remote_path: &str,
        local_path: &str,
        transfer_id: String,
        cancel_token: CancellationToken,
        on_progress: EventSink<TransferProgress>,
    ) -> Result<(), AppError> {
        let valid_remote = validate_remote_path(remote_path)?;
        let local = validate_local_path(local_path)?;
        let file_name = Path::new(&valid_remote)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download")
            .to_string();

        let meta = self
            .session
            .metadata(valid_remote.clone())
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;
        let total_bytes = meta.size.unwrap_or(0);

        let mut remote_file = self
            .session
            .open(valid_remote)
            .await
            .map_err(|e| AppError::Sftp(e.to_string()))?;
        let mut local_file = tokio::fs::File::create(&local).await?;

        let progress = ProgressReporter {
            channel: &on_progress,
            transfer_id: &transfer_id,
            direction: TransferDirection::Download,
            file_name: &file_name,
            total_bytes,
        };
        progress.emit(0, 0.0, TransferStatus::Running, None);

        let started = Instant::now();
        let mut last_emit = started;
        let mut transferred: u64 = 0;
        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];

        let outcome = loop {
            let read = tokio::select! {
                _ = cancel_token.cancelled() => break Err(TransferAbort::Cancelled),
                res = remote_file.read(&mut buf) => res,
            };
            let n = match read {
                Ok(0) => break Ok(()),
                Ok(n) => n,
                Err(e) => break Err(TransferAbort::failed(
                    e.to_string(),
                    AppError::Sftp(e.to_string()),
                )),
            };

            if let Err(e) = local_file.write_all(&buf[..n]).await {
                break Err(TransferAbort::failed(e.to_string(), AppError::Io(e)));
            }

            transferred += n as u64;
            if last_emit.elapsed() >= PROGRESS_INTERVAL {
                progress.running(transferred, started.elapsed());
                last_emit = Instant::now();
            }
        };

        let outcome = match outcome {
            Ok(()) => local_file.flush().await.map_err(|e| {
                TransferAbort::failed(e.to_string(), AppError::Io(e))
            }),
            Err(abort) => Err(abort),
        };
        let _ = remote_file.close().await;

        progress.final_state(transferred, started.elapsed(), &outcome);
        match outcome {
            Ok(()) => Ok(()),
            Err(abort) => {
                // Never leave a truncated local file behind
                drop(local_file);
                let _ = tokio::time::timeout(CLEANUP_TIMEOUT, tokio::fs::remove_file(&local)).await;
                Err(abort.into_error())
            }
        }
    }

    /// Removes a file that an interrupted upload created.
    async fn discard_partial_upload(&self, remote_path: &str) {
        let _ = tokio::time::timeout(CLEANUP_TIMEOUT, self.session.remove_file(remote_path)).await;
    }

    pub async fn close(&self) {
        let _ = self.session.close().await;
    }
}

/// How a transfer ended before all bytes were moved.
enum TransferAbort {
    Cancelled,
    Failed { message: String, error: AppError },
}

impl TransferAbort {
    fn failed(message: impl Into<String>, error: AppError) -> Self {
        Self::Failed {
            message: message.into(),
            error,
        }
    }

    fn status(&self) -> TransferStatus {
        match self {
            Self::Cancelled => TransferStatus::Cancelled,
            Self::Failed { .. } => TransferStatus::Failed,
        }
    }

    fn error_message(&self) -> Option<String> {
        match self {
            Self::Cancelled => None,
            Self::Failed { message, .. } => Some(message.clone()),
        }
    }

    fn into_error(self) -> AppError {
        match self {
            Self::Cancelled => AppError::TransferCancelled,
            Self::Failed { error, .. } => error,
        }
    }
}

/// The fields shared by every progress event of a single transfer.
struct ProgressReporter<'a> {
    channel: &'a EventSink<TransferProgress>,
    transfer_id: &'a str,
    direction: TransferDirection,
    file_name: &'a str,
    total_bytes: u64,
}

impl ProgressReporter<'_> {
    fn emit(&self, bytes_transferred: u64, speed_bps: f64, status: TransferStatus, error: Option<String>) {
        let _ = self.channel.send(TransferProgress {
            transfer_id: self.transfer_id.to_string(),
            direction: self.direction,
            file_name: self.file_name.to_string(),
            bytes_transferred,
            total_bytes: self.total_bytes,
            speed_bps,
            status,
            error,
        });
    }

    fn running(&self, bytes_transferred: u64, elapsed: Duration) {
        self.emit(
            bytes_transferred,
            transfer_speed(bytes_transferred, elapsed),
            TransferStatus::Running,
            None,
        );
    }

    /// Reports the terminal state of a transfer.
    fn final_state(&self, bytes_transferred: u64, elapsed: Duration, outcome: &Result<(), TransferAbort>) {
        match outcome {
            Ok(()) => self.emit(
                bytes_transferred,
                transfer_speed(bytes_transferred, elapsed),
                TransferStatus::Completed,
                None,
            ),
            Err(abort) => self.emit(bytes_transferred, 0.0, abort.status(), abort.error_message()),
        }
    }
}

/// Average throughput so far; elapsed is floored so the first event is not a division by zero.
fn transfer_speed(bytes: u64, elapsed: Duration) -> f64 {
    bytes as f64 / elapsed.as_secs_f64().max(0.001)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_and_unsafe_filenames() {
        assert!(validate_filename("").is_err());
        assert!(validate_filename(".").is_err());
        assert!(validate_filename("..").is_err());
        assert!(validate_filename("../secret").is_err());
        assert!(validate_filename("..\\secret").is_err());
        assert!(validate_filename("a/b").is_err());
        assert!(validate_filename("a\\b").is_err());
        assert!(validate_filename("bad\0name").is_err());

        assert_eq!(validate_filename("nginx.conf").unwrap(), "nginx.conf");
        assert_eq!(validate_filename("  app.log ").unwrap(), "app.log");

        // Rejections name their reason so the frontend can localize the message
        let err = validate_filename("a/b").unwrap_err();
        assert!(matches!(
            err,
            AppError::InvalidPath(PathRejection::InvalidFilename(name)) if name == "a/b"
        ));
        assert!(matches!(
            validate_remote_path("\0"),
            Err(AppError::InvalidPath(PathRejection::EmptyOrNulPath))
        ));
        assert!(matches!(
            validate_deletable_path("/"),
            Err(AppError::InvalidPath(PathRejection::DeleteRootRefused))
        ));
        // Only the root itself is protected; aliases of it resolve to the same path
        assert_eq!(validate_deletable_path("/var/www/.").unwrap(), "/var/www");
    }

    #[test]
    fn normalizes_and_joins_remote_paths() {
        assert_eq!(normalize_remote_path("/"), "/");
        assert_eq!(normalize_remote_path("/var//log/../www/."), "/var/www");
        assert_eq!(normalize_remote_path("/../../etc"), "/etc");
        assert_eq!(
            join_remote_path("/var/www/", "index.html").unwrap(),
            "/var/www/index.html"
        );
        assert_eq!(join_remote_path("/", "etc").unwrap(), "/etc");
        assert!(join_remote_path("/var/www", "../etc").is_err());
    }

    #[test]
    fn decodes_and_encodes_editable_text_files() {
        let lf = decode_editable_bytes("/etc/nginx.conf".into(), b"server {\n}\n".to_vec()).unwrap();
        assert_eq!(lf.content, "server {\n}\n");
        assert_eq!(lf.line_ending, "lf");
        assert!(!lf.lossy_decoded);
        assert_eq!(encode_editable_text(&lf.content, &lf.line_ending), b"server {\n}\n");

        let crlf =
            decode_editable_bytes("C:\\app\\config.ini".into(), b"a=1\r\nb=2\r\n".to_vec())
                .unwrap();
        assert_eq!(crlf.content, "a=1\nb=2\n");
        assert_eq!(crlf.line_ending, "crlf");
        assert!(!crlf.lossy_decoded);
        assert_eq!(
            encode_editable_text(&crlf.content, &crlf.line_ending),
            b"a=1\r\nb=2\r\n"
        );

        let lossy =
            decode_editable_bytes("/var/log/app.log".into(), vec![b'o', b'k', 0xFF, b'\n'])
                .unwrap();
        assert!(lossy.lossy_decoded);
        assert!(lossy.content.starts_with("ok"));

        let bin = decode_editable_bytes("/bin/ls".into(), vec![0x7F, b'E', b'L', b'F', 0x00])
            .unwrap_err();
        assert!(matches!(bin, AppError::BinaryFileNotEditable(name) if name == "ls"));

        let big = decode_editable_bytes(
            "/var/log/huge.log".into(),
            vec![b'a'; (MAX_EDIT_FILE_BYTES as usize) + 1],
        )
        .unwrap_err();
        assert!(matches!(big, AppError::FileTooLargeToEdit { .. }));
    }
}
