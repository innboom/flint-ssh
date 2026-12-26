use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use crate::events::EventSink;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::error::{AppError, PathRejection};
use crate::models::{
    ExecOutputEvent, ExecResult, FileContent, SftpEntry, TerminalCloseReason, TerminalEvent,
    TransferDirection, TransferProgress, TransferStatus, MAX_EDIT_FILE_BYTES,
};
use crate::ssh::manager::{ShellCmd, EXEC_TIMEOUT, MAX_EXEC_OUTPUT};
use crate::ssh::sftp::{
    decode_editable_bytes, validate_filename, validate_local_path, SftpDirListing,
};

const COPY_CHUNK_SIZE: usize = 64 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const PTY_READ_CHUNK_SIZE: usize = 8192;

/// Returns the current user's home directory, falling back to root.
pub fn local_home_dir() -> String {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "C:\\".to_string()
            } else {
                "/".to_string()
            }
        })
}

/// Spawns a local interactive PTY login shell and wires it to `ShellCmd` and `TerminalEvent`.
pub fn spawn_local_pty(
    cols: u32,
    rows: u32,
    home_dir: &str,
    on_event: EventSink<TerminalEvent>,
) -> Result<mpsc::Sender<ShellCmd>, AppError> {
    let pty_system = native_pty_system();
    let initial_size = PtySize {
        rows: rows.clamp(4, u16::MAX as u32) as u16,
        cols: cols.clamp(10, u16::MAX as u32) as u16,
        pixel_width: 0,
        pixel_height: 0,
    };
    let pair = pty_system
        .openpty(initial_size)
        .map_err(|e| AppError::Ssh(format!("Failed to open local PTY: {e}")))?;

    let mut cmd = build_shell_command(home_dir);
    cmd.cwd(home_dir);

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| AppError::Ssh(format!("Failed to spawn local shell: {e}")))?;
    // Drop the slave side immediately so EOF propagates when the child exits.
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| AppError::Ssh(format!("Failed to clone PTY reader: {e}")))?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|e| AppError::Ssh(format!("Failed to take PTY writer: {e}")))?;
    let master = pair.master;

    let reader_event = on_event.clone();
    std::thread::spawn(move || {
        let mut buf = vec![0u8; PTY_READ_CHUNK_SIZE];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => {
                    let _ = reader_event.send(TerminalEvent::Closed {
                        reason: TerminalCloseReason::RemoteClosed,
                        cause: None,
                    });
                    break;
                }
                Ok(n) => {
                    let data_b64 = BASE64.encode(&buf[..n]);
                    if reader_event.send(TerminalEvent::Data { data_b64 }).is_err() {
                        break;
                    }
                }
                Err(_) => {
                    let _ = reader_event.send(TerminalEvent::Closed {
                        reason: TerminalCloseReason::RemoteClosed,
                        cause: None,
                    });
                    break;
                }
            }
        }
    });

    let (shell_tx, mut shell_rx) = mpsc::channel::<ShellCmd>(256);
    std::thread::spawn(move || {
        while let Some(cmd) = shell_rx.blocking_recv() {
            match cmd {
                ShellCmd::Input(bytes) => {
                    if let Err(err) = writer.write_all(&bytes).and_then(|_| writer.flush()) {
                        let _ = on_event.send(TerminalEvent::Closed {
                            reason: TerminalCloseReason::WriteFailed,
                            cause: Some(err.to_string()),
                        });
                        break;
                    }
                }
                ShellCmd::Resize { cols, rows } => {
                    let _ = master.resize(PtySize {
                        rows: rows.clamp(4, u16::MAX as u32) as u16,
                        cols: cols.clamp(10, u16::MAX as u32) as u16,
                        pixel_width: 0,
                        pixel_height: 0,
                    });
                }
                ShellCmd::Close => {
                    let _ = child.kill();
                    break;
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    });

    Ok(shell_tx)
}

fn build_shell_command(_home_dir: &str) -> CommandBuilder {
    #[cfg(unix)]
    {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty() && Path::new(s).exists())
            .unwrap_or_else(|| {
                if Path::new("/bin/zsh").exists() {
                    "/bin/zsh".to_string()
                } else if Path::new("/bin/bash").exists() {
                    "/bin/bash".to_string()
                } else {
                    "/bin/sh".to_string()
                }
            });
        let mut cmd = CommandBuilder::new(shell);
        cmd.arg("-l");
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        if std::env::var_os("LANG").is_none() {
            cmd.env("LANG", "en_US.UTF-8");
        }
        cmd
    }

    #[cfg(windows)]
    {
        let shell = std::env::var("COMSPEC")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "powershell.exe".to_string());
        let mut cmd = CommandBuilder::new(shell);
        cmd.env("TERM", "xterm-256color");
        cmd
    }
}

/// Runs a non-interactive shell command locally for the AI assistant.
pub async fn exec_local_command(
    command: &str,
    home_dir: &str,
    on_output: Option<EventSink<ExecOutputEvent>>,
) -> Result<ExecResult, AppError> {
    let command = command.trim();
    if command.is_empty() {
        return Err(AppError::InvalidInput("Command cannot be empty".to_string()));
    }
    if command.len() > 8192 {
        return Err(AppError::InvalidInput(
            "Command is too long (max 8192 bytes)".to_string(),
        ));
    }

    #[cfg(unix)]
    let mut proc = {
        let mut cmd = Command::new("sh");
        cmd.arg("-lc").arg(command);
        cmd
    };

    #[cfg(windows)]
    let mut proc = {
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(command);
        cmd
    };

    proc.current_dir(home_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = proc.spawn()?;
    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| AppError::Ssh("Failed to capture stdout".to_string()))?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| AppError::Ssh("Failed to capture stderr".to_string()))?;

    let work = async {
        let (stdout_res, stderr_res, status_res) = tokio::join!(
            read_capped(stdout_pipe, on_output.as_ref(), false),
            read_capped(stderr_pipe, on_output.as_ref(), true),
            child.wait()
        );
        let (stdout, out_trunc) = stdout_res?;
        let (stderr, err_trunc) = stderr_res?;
        let status = status_res?;
        Ok::<_, AppError>((stdout, stderr, out_trunc || err_trunc, status))
    };

    match tokio::time::timeout(EXEC_TIMEOUT, work).await {
        Ok(res) => {
            let (stdout, stderr, truncated, status) = res?;
            #[cfg(unix)]
            let exit_code = {
                use std::os::unix::process::ExitStatusExt;
                status
                    .code()
                    .map(i64::from)
                    .or_else(|| status.signal().map(|sig| 128 + i64::from(sig)))
            };
            #[cfg(not(unix))]
            let exit_code = status.code().map(i64::from);

            Ok(ExecResult {
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
                exit_code,
                truncated,
                timed_out: false,
            })
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Ok(ExecResult {
                stdout: String::new(),
                stderr: String::new(),
                exit_code: None,
                truncated: false,
                timed_out: true,
            })
        }
    }
}

async fn read_capped<R: AsyncRead + Unpin>(
    mut reader: R,
    on_output: Option<&EventSink<ExecOutputEvent>>,
    is_stderr: bool,
) -> Result<(Vec<u8>, bool), AppError> {
    let mut output = Vec::new();
    let mut truncated = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let remaining = MAX_EXEC_OUTPUT.saturating_sub(output.len());
        let added = if remaining == 0 {
            truncated = true;
            &[][..]
        } else if n > remaining {
            truncated = true;
            &buf[..remaining]
        } else {
            &buf[..n]
        };
        if !added.is_empty() {
            output.extend_from_slice(added);
            if let Some(ch) = on_output {
                let text = String::from_utf8_lossy(added).into_owned();
                let event = if is_stderr {
                    ExecOutputEvent::Stderr { text }
                } else {
                    ExecOutputEvent::Stdout { text }
                };
                let _ = ch.send(event);
            }
        }
    }
    Ok((output, truncated))
}

// ---------------------------------------------------------------------------
// Local filesystem operations (backing the Files pane for local sessions)
// ---------------------------------------------------------------------------

fn validate_fs_path(path: &str) -> Result<PathBuf, AppError> {
    if path.is_empty() || path.contains('\0') {
        return Err(AppError::InvalidPath(PathRejection::EmptyOrNulPath));
    }
    Ok(PathBuf::from(path))
}

async fn resolve_browse_path(path: &str, home_dir: &str) -> Result<PathBuf, AppError> {
    let trimmed = path.trim();
    if trimmed.contains('\0') {
        return Err(AppError::InvalidPath(PathRejection::EmptyOrNulPath));
    }
    let candidate = if trimmed.is_empty() || trimmed == "~" {
        PathBuf::from(home_dir)
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        PathBuf::from(home_dir).join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    Ok(tokio::fs::canonicalize(&candidate).await?)
}

#[cfg(unix)]
fn format_permissions(meta: &std::fs::Metadata) -> String {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode();
    let mut out = String::with_capacity(9);
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        out.push(if bits & 0o4 != 0 { 'r' } else { '-' });
        out.push(if bits & 0o2 != 0 { 'w' } else { '-' });
        out.push(if bits & 0o1 != 0 { 'x' } else { '-' });
    }
    out
}

#[cfg(not(unix))]
fn format_permissions(meta: &std::fs::Metadata) -> String {
    if meta.permissions().readonly() {
        "r--r--r--".to_string()
    } else {
        "rw-rw-rw-".to_string()
    }
}

pub async fn list_dir(path: &str, home_dir: &str) -> Result<SftpDirListing, AppError> {
    let resolved = resolve_browse_path(path, home_dir).await?;
    let mut read_dir = tokio::fs::read_dir(&resolved).await?;
    let mut entries = Vec::new();

    while let Some(entry) = read_dir.next_entry().await? {
        let name = entry.file_name().to_string_lossy().into_owned();
        let entry_path = entry.path();
        let symlink_meta = tokio::fs::symlink_metadata(&entry_path).await.ok();
        let is_symlink = symlink_meta
            .as_ref()
            .is_some_and(|m| m.file_type().is_symlink());
        let meta = match tokio::fs::metadata(&entry_path).await {
            Ok(meta) => Some(meta),
            Err(_) => symlink_meta,
        };

        let (is_dir, size, permissions, modified_ts) = if let Some(meta) = meta {
            let modified_ts = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            (
                meta.is_dir(),
                if meta.is_dir() { 0 } else { meta.len() },
                format_permissions(&meta),
                modified_ts,
            )
        } else {
            (false, 0, "---------".to_string(), None)
        };

        entries.push(SftpEntry {
            name,
            path: entry_path.to_string_lossy().into_owned(),
            is_dir,
            is_symlink,
            size,
            permissions,
            modified_ts,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(SftpDirListing {
        path: resolved.to_string_lossy().into_owned(),
        entries,
    })
}

pub async fn mkdir(parent_dir: &str, folder_name: &str) -> Result<String, AppError> {
    let clean_name = validate_filename(folder_name)?;
    let parent = validate_fs_path(parent_dir)?;
    let target = parent.join(clean_name);
    tokio::fs::create_dir(&target).await?;
    Ok(target.to_string_lossy().into_owned())
}

pub async fn rename(old_path: &str, new_name: &str) -> Result<String, AppError> {
    let valid_old = validate_fs_path(old_path)?;
    let clean_name = validate_filename(new_name)?;
    let parent = valid_old.parent().unwrap_or_else(|| Path::new("/"));
    let new_path = parent.join(clean_name);
    tokio::fs::rename(&valid_old, &new_path).await?;
    Ok(new_path.to_string_lossy().into_owned())
}

pub async fn delete(path: &str, is_dir: bool) -> Result<(), AppError> {
    let valid = validate_fs_path(path)?;
    if valid == Path::new("/") || valid.parent().is_none() {
        return Err(AppError::InvalidPath(PathRejection::DeleteRootRefused));
    }
    if is_dir {
        tokio::fs::remove_dir_all(&valid).await?;
    } else {
        tokio::fs::remove_file(&valid).await?;
    }
    Ok(())
}

pub async fn create_file(parent_dir: &str, file_name: &str) -> Result<String, AppError> {
    let clean_name = validate_filename(file_name)?;
    let parent = validate_fs_path(parent_dir)?;
    let target = parent.join(clean_name);
    if tokio::fs::try_exists(&target).await.unwrap_or(false) {
        return Err(AppError::FileExists(target.to_string_lossy().into_owned()));
    }
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .await?;
    file.flush().await?;
    Ok(target.to_string_lossy().into_owned())
}

pub async fn read_text_file(path: &str) -> Result<FileContent, AppError> {
    let valid = validate_fs_path(path)?;
    let meta = tokio::fs::metadata(&valid).await?;
    if meta.is_dir() {
        return Err(AppError::IsDirectory(valid.to_string_lossy().into_owned()));
    }
    if meta.len() > MAX_EDIT_FILE_BYTES {
        return Err(AppError::FileTooLargeToEdit {
            size: meta.len(),
            max_bytes: MAX_EDIT_FILE_BYTES,
        });
    }

    let mut file = tokio::fs::File::open(&valid).await?;
    let cap = (MAX_EDIT_FILE_BYTES as usize) + 1;
    let mut bytes = Vec::with_capacity(meta.len().min(MAX_EDIT_FILE_BYTES) as usize);
    let mut buf = vec![0u8; COPY_CHUNK_SIZE];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let take = n.min(cap.saturating_sub(bytes.len()));
        bytes.extend_from_slice(&buf[..take]);
        if bytes.len() > MAX_EDIT_FILE_BYTES as usize {
            return Err(AppError::FileTooLargeToEdit {
                size: meta.len().max(bytes.len() as u64),
                max_bytes: MAX_EDIT_FILE_BYTES,
            });
        }
    }

    decode_editable_bytes(valid.to_string_lossy().into_owned(), bytes)
}

pub async fn write_text_file(path: &str, data: &[u8]) -> Result<(), AppError> {
    let valid = validate_fs_path(path)?;
    let mut file = tokio::fs::File::create(&valid).await?;
    file.write_all(data).await?;
    file.flush().await?;
    Ok(())
}

pub async fn upload_file(
    local_path: &str,
    target_dir: &str,
    overwrite: bool,
    transfer_id: String,
    cancel_token: CancellationToken,
    on_progress: EventSink<TransferProgress>,
) -> Result<(), AppError> {
    let src = validate_local_path(local_path)?;
    let raw_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(PathRejection::InvalidLocalFilename)?;
    let file_name = validate_filename(raw_name)?.to_string();
    let dst_dir = validate_fs_path(target_dir)?;
    let dst = dst_dir.join(&file_name);

    let src_meta = tokio::fs::metadata(&src).await?;
    if src_meta.is_dir() {
        return Err(AppError::IsDirectory(file_name));
    }

    if let (Ok(src_canon), Ok(dst_canon)) = (
        tokio::fs::canonicalize(&src).await,
        tokio::fs::canonicalize(&dst).await,
    ) {
        if src_canon == dst_canon {
            return Err(AppError::InvalidInput(
                "Source and destination are the same file".to_string(),
            ));
        }
    }

    let preexisting = tokio::fs::try_exists(&dst).await.unwrap_or(false);
    if preexisting && !overwrite {
        return Err(AppError::FileExists(dst.to_string_lossy().into_owned()));
    }

    copy_with_progress(
        &src,
        &dst,
        !preexisting,
        TransferDirection::Upload,
        &file_name,
        src_meta.len(),
        &transfer_id,
        cancel_token,
        &on_progress,
    )
    .await
}

pub async fn download_file(
    src_path: &str,
    dest_path: &str,
    transfer_id: String,
    cancel_token: CancellationToken,
    on_progress: EventSink<TransferProgress>,
) -> Result<(), AppError> {
    let src = validate_fs_path(src_path)?;
    let dst = validate_local_path(dest_path)?;
    let file_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("download")
        .to_string();

    let src_meta = tokio::fs::metadata(&src).await?;
    if src_meta.is_dir() {
        return Err(AppError::IsDirectory(file_name));
    }

    if let (Ok(src_canon), Ok(dst_canon)) = (
        tokio::fs::canonicalize(&src).await,
        tokio::fs::canonicalize(&dst).await,
    ) {
        if src_canon == dst_canon {
            return Err(AppError::InvalidInput(
                "Source and destination are the same file".to_string(),
            ));
        }
    }

    copy_with_progress(
        &src,
        &dst,
        true,
        TransferDirection::Download,
        &file_name,
        src_meta.len(),
        &transfer_id,
        cancel_token,
        &on_progress,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn copy_with_progress(
    src: &Path,
    dst: &Path,
    remove_dst_on_abort: bool,
    direction: TransferDirection,
    file_name: &str,
    total_bytes: u64,
    transfer_id: &str,
    cancel_token: CancellationToken,
    on_progress: &EventSink<TransferProgress>,
) -> Result<(), AppError> {
    let mut reader = tokio::fs::File::open(src).await?;
    let mut writer = tokio::fs::File::create(dst).await?;

    let emit = |bytes_transferred: u64, speed_bps: f64, status: TransferStatus, error: Option<String>| {
        let _ = on_progress.send(TransferProgress {
            transfer_id: transfer_id.to_string(),
            direction,
            file_name: file_name.to_string(),
            bytes_transferred,
            total_bytes,
            speed_bps,
            status,
            error,
        });
    };

    emit(0, 0.0, TransferStatus::Running, None);

    let started = Instant::now();
    let mut last_emit = started;
    let mut transferred: u64 = 0;
    let mut buf = vec![0u8; COPY_CHUNK_SIZE];

    let outcome: Result<(), (TransferStatus, Option<String>, AppError)> = loop {
        let read = tokio::select! {
            _ = cancel_token.cancelled() => {
                break Err((TransferStatus::Cancelled, None, AppError::TransferCancelled))
            }
            res = reader.read(&mut buf) => res,
        };
        let n = match read {
            Ok(0) => break Ok(()),
            Ok(n) => n,
            Err(err) => {
                let msg = err.to_string();
                break Err((TransferStatus::Failed, Some(msg), AppError::Io(err)));
            }
        };

        if let Err(err) = writer.write_all(&buf[..n]).await {
            let msg = err.to_string();
            break Err((TransferStatus::Failed, Some(msg), AppError::Io(err)));
        }

        transferred += n as u64;
        if last_emit.elapsed() >= PROGRESS_INTERVAL {
            let speed = transferred as f64 / started.elapsed().as_secs_f64().max(0.001);
            emit(transferred, speed, TransferStatus::Running, None);
            last_emit = Instant::now();
        }
    };

    let outcome = match outcome {
        Ok(()) => match writer.flush().await {
            Ok(()) => Ok(()),
            Err(err) => {
                let msg = err.to_string();
                Err((TransferStatus::Failed, Some(msg), AppError::Io(err)))
            }
        },
        Err(abort) => Err(abort),
    };

    match outcome {
        Ok(()) => {
            let speed = transferred as f64 / started.elapsed().as_secs_f64().max(0.001);
            emit(transferred, speed, TransferStatus::Completed, None);
            Ok(())
        }
        Err((status, message, err)) => {
            drop(writer);
            if remove_dst_on_abort {
                let _ = tokio::fs::remove_file(dst).await;
            }
            emit(transferred, 0.0, status, message);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flux-local-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn exec_local_command_captures_output_and_exit_code() {
        let home = local_home_dir();
        let ok = exec_local_command("echo hello-local", &home, None).await.unwrap();
        assert_eq!(ok.exit_code, Some(0));
        assert_eq!(ok.stdout.trim(), "hello-local");
        assert!(!ok.timed_out);
        assert!(!ok.truncated);

        let fail = exec_local_command("exit 7", &home, None).await.unwrap();
        assert_eq!(fail.exit_code, Some(7));
    }

    #[tokio::test]
    async fn local_fs_crud_works_in_temp_dir() {
        let dir = temp_dir();
        let dir_str = dir.to_string_lossy().into_owned();

        let created_dir = mkdir(&dir_str, "sub").await.unwrap();
        assert!(Path::new(&created_dir).is_dir());

        let file_path = Path::new(&created_dir).join("alpha.txt");
        tokio::fs::write(&file_path, b"hello").await.unwrap();

        let listing = list_dir(&created_dir, &dir_str).await.unwrap();
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].name, "alpha.txt");
        assert_eq!(listing.entries[0].size, 5);
        assert!(!listing.entries[0].is_dir);

        let renamed = rename(&file_path.to_string_lossy(), "beta.txt")
            .await
            .unwrap();
        assert!(Path::new(&renamed).exists());
        assert!(!file_path.exists());

        delete(&renamed, false).await.unwrap();
        assert!(!Path::new(&renamed).exists());

        delete(&created_dir, true).await.unwrap();
        assert!(!Path::new(&created_dir).exists());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn local_create_read_and_write_text_file_works() {
        let dir = temp_dir();
        let dir_str = dir.to_string_lossy().into_owned();

        let created = create_file(&dir_str, "service.conf").await.unwrap();
        assert!(Path::new(&created).is_file());
        assert!(matches!(
            create_file(&dir_str, "service.conf").await,
            Err(AppError::FileExists(_))
        ));

        write_text_file(&created, b"port=8080\r\nenv=prod\r\n")
            .await
            .unwrap();
        let loaded = read_text_file(&created).await.unwrap();
        assert_eq!(loaded.content, "port=8080\nenv=prod\n");
        assert_eq!(loaded.line_ending, "crlf");
        assert!(!loaded.lossy_decoded);

        let bin_path = dir.join("app.bin");
        tokio::fs::write(&bin_path, &[0x89, b'P', b'N', b'G', 0x00])
            .await
            .unwrap();
        assert!(matches!(
            read_text_file(&bin_path.to_string_lossy()).await,
            Err(AppError::BinaryFileNotEditable(_))
        ));

        let _ = std::fs::remove_dir_all(dir);
    }
}
