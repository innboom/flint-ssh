use serde::Serialize;
use thiserror::Error;

/// Why an authentication attempt did not succeed. The variant name reaches the
/// frontend as a stable `reason` key so it can localize the message.
#[derive(Debug, Error)]
pub enum AuthFailure {
    #[error("Password is required")]
    PasswordRequired,
    #[error("No saved password found")]
    NoSavedPassword,
    #[error("Invalid username or password")]
    InvalidCredentials,
    #[error("Private key path is required")]
    PrivateKeyPathRequired,
    #[error("Failed to load private key: {0}")]
    PrivateKeyLoadFailed(String),
    #[error("Public key authentication rejected by server")]
    PublicKeyRejected,
}

impl AuthFailure {
    fn reason(&self) -> &'static str {
        match self {
            Self::PasswordRequired => "password_required",
            Self::NoSavedPassword => "no_saved_password",
            Self::InvalidCredentials => "invalid_credentials",
            Self::PrivateKeyPathRequired => "private_key_path_required",
            Self::PrivateKeyLoadFailed(_) => "private_key_load_failed",
            Self::PublicKeyRejected => "public_key_rejected",
        }
    }

    fn cause(&self) -> Option<&str> {
        match self {
            Self::PrivateKeyLoadFailed(cause) => Some(cause),
            _ => None,
        }
    }
}

/// Why a path or file name was rejected before reaching the server.
#[derive(Debug, Error)]
pub enum PathRejection {
    #[error("Invalid file or folder name: '{0}'")]
    InvalidFilename(String),
    #[error("Path cannot be empty or contain NUL bytes")]
    EmptyOrNulPath,
    #[error("Invalid local filename")]
    InvalidLocalFilename,
    #[error("Refusing to delete root directory")]
    DeleteRootRefused,
}

impl PathRejection {
    fn reason(&self) -> &'static str {
        match self {
            Self::InvalidFilename(_) => "invalid_filename",
            Self::EmptyOrNulPath => "empty_or_nul_path",
            Self::InvalidLocalFilename => "invalid_local_filename",
            Self::DeleteRootRefused => "delete_root_refused",
        }
    }

    fn name(&self) -> Option<&str> {
        match self {
            Self::InvalidFilename(name) => Some(name),
            _ => None,
        }
    }
}

/// Why a backup export, inspect, or import operation failed.
#[derive(Debug, Error)]
pub enum BackupFailure {
    #[error("Invalid or unsupported backup file format")]
    InvalidFormat,
    #[error("Unsupported backup version: {0}")]
    UnsupportedVersion(u32),
    #[error("A passphrase is required for encrypted credentials")]
    PassphraseRequired,
    #[error("Incorrect backup passphrase or corrupted encrypted data")]
    WrongPassphrase,
    #[error("Invalid backup data: {0}")]
    InvalidData(String),
}

impl BackupFailure {
    fn reason(&self) -> &'static str {
        match self {
            Self::InvalidFormat => "invalid_format",
            Self::UnsupportedVersion(_) => "unsupported_version",
            Self::PassphraseRequired => "passphrase_required",
            Self::WrongPassphrase => "wrong_passphrase",
            Self::InvalidData(_) => "invalid_data",
        }
    }

    fn cause(&self) -> Option<&str> {
        match self {
            Self::InvalidData(cause) => Some(cause),
            _ => None,
        }
    }

    fn version(&self) -> Option<u32> {
        match self {
            Self::UnsupportedVersion(version) => Some(*version),
            _ => None,
        }
    }
}

#[derive(Debug, Error)]
pub enum AppError {
    #[error("Untrusted host key for {host}:{port}")]
    HostKeyUntrusted {
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
        /// Key algorithms already trusted for this host. A known host presenting
        /// a never-seen algorithm deserves extra scrutiny.
        known_key_types: Vec<String>,
    },

    #[error("Host key changed for {host}:{port}")]
    HostKeyChanged {
        host: String,
        port: u16,
        key_type: String,
        expected_fingerprint: String,
        actual_fingerprint: String,
    },

    #[error("Authentication failed: {0}")]
    AuthFailed(#[from] AuthFailure),

    #[error("Invalid path or filename: {0}")]
    InvalidPath(#[from] PathRejection),

    #[error("Transfer cancelled")]
    TransferCancelled,

    #[error("Session not found: {0}")]
    SessionNotFound(String),

    #[error("Keychain error: {0}")]
    Keychain(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("SSH error: {0}")]
    Ssh(String),

    #[error("SFTP error: {0}")]
    Sftp(String),

    #[error("Timed out connecting to {host}:{port} after {seconds}s")]
    ConnectTimeout {
        host: String,
        port: u16,
        seconds: u64,
    },

    #[error("Remote file already exists: {0}")]
    FileExists(String),

    #[error("SFTP subsystem is not available on this server")]
    SftpUnavailable,

    #[error("Cannot upload a directory: {0}")]
    IsDirectory(String),

    #[error("File is too large to edit directly ({size} bytes, limit {max_bytes} bytes)")]
    FileTooLargeToEdit { size: u64, max_bytes: u64 },

    #[error("Binary file cannot be edited as text: {0}")]
    BinaryFileNotEditable(String),

    #[error("AI request failed: {0}")]
    Ai(String),

    #[error("AI request cancelled")]
    AiCancelled,

    #[error("Backup error: {0}")]
    Backup(#[from] BackupFailure),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorPayload {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<serde_json::Value>,
}

/// Wraps a free-form detail in the shape the frontend expects for localized "label: cause" messages.
fn with_cause(cause: impl Into<String>) -> Option<serde_json::Value> {
    Some(serde_json::json!({ "cause": cause.into() }))
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        // `message` stays English as a fallback and for logs; the frontend localizes from `code` + `details`.
        let message = self.to_string();
        let payload = match self {
            AppError::HostKeyUntrusted {
                host,
                port,
                key_type,
                fingerprint,
                known_key_types,
            } => ErrorPayload {
                code: "HOST_KEY_UNTRUSTED",
                message,
                details: Some(serde_json::json!({
                    "host": host,
                    "port": port,
                    "keyType": key_type,
                    "fingerprint": fingerprint,
                    "knownKeyTypes": known_key_types,
                })),
            },
            AppError::HostKeyChanged {
                host,
                port,
                key_type,
                expected_fingerprint,
                actual_fingerprint,
            } => ErrorPayload {
                code: "HOST_KEY_CHANGED",
                message,
                details: Some(serde_json::json!({
                    "host": host,
                    "port": port,
                    "keyType": key_type,
                    "expectedFingerprint": expected_fingerprint,
                    "actualFingerprint": actual_fingerprint,
                })),
            },
            AppError::AuthFailed(failure) => ErrorPayload {
                code: "AUTH_FAILED",
                message,
                details: Some(match failure.cause() {
                    Some(cause) => serde_json::json!({
                        "reason": failure.reason(),
                        "cause": cause,
                    }),
                    None => serde_json::json!({ "reason": failure.reason() }),
                }),
            },
            AppError::InvalidPath(rejection) => ErrorPayload {
                code: "INVALID_PATH",
                message,
                details: Some(match rejection.name() {
                    Some(name) => serde_json::json!({
                        "reason": rejection.reason(),
                        "name": name,
                    }),
                    None => serde_json::json!({ "reason": rejection.reason() }),
                }),
            },
            AppError::ConnectTimeout {
                host,
                port,
                seconds,
            } => ErrorPayload {
                code: "CONNECT_TIMEOUT",
                message,
                details: Some(serde_json::json!({
                    "host": host,
                    "port": port,
                    "seconds": seconds,
                })),
            },
            AppError::FileExists(path) => ErrorPayload {
                code: "FILE_EXISTS",
                message,
                details: Some(serde_json::json!({ "path": path })),
            },
            AppError::IsDirectory(name) => ErrorPayload {
                code: "IS_DIRECTORY",
                message,
                details: Some(serde_json::json!({ "name": name })),
            },
            AppError::FileTooLargeToEdit { size, max_bytes } => ErrorPayload {
                code: "FILE_TOO_LARGE_TO_EDIT",
                message,
                details: Some(serde_json::json!({
                    "size": size,
                    "maxBytes": max_bytes,
                })),
            },
            AppError::BinaryFileNotEditable(name) => ErrorPayload {
                code: "BINARY_FILE_NOT_EDITABLE",
                message,
                details: Some(serde_json::json!({ "name": name })),
            },
            AppError::TransferCancelled => ErrorPayload {
                code: "TRANSFER_CANCELLED",
                message,
                details: None,
            },
            AppError::SessionNotFound(_) => ErrorPayload {
                code: "SESSION_NOT_FOUND",
                message,
                details: None,
            },
            AppError::InvalidInput(cause) => ErrorPayload {
                code: "INVALID_INPUT",
                message,
                details: with_cause(cause),
            },
            AppError::Keychain(cause) => ErrorPayload {
                code: "KEYCHAIN_ERROR",
                message,
                details: with_cause(cause),
            },
            AppError::Io(cause) => ErrorPayload {
                code: "IO_ERROR",
                message,
                details: with_cause(cause.to_string()),
            },
            AppError::Ssh(cause) => ErrorPayload {
                code: "SSH_ERROR",
                message,
                details: with_cause(cause),
            },
            AppError::Sftp(cause) => ErrorPayload {
                code: "SFTP_ERROR",
                message,
                details: with_cause(cause),
            },
            AppError::SftpUnavailable => ErrorPayload {
                code: "SFTP_UNAVAILABLE",
                message,
                details: None,
            },
            AppError::Ai(cause) => ErrorPayload {
                code: "AI_ERROR",
                message,
                details: with_cause(cause),
            },
            AppError::AiCancelled => ErrorPayload {
                code: "AI_CANCELLED",
                message,
                details: None,
            },
            AppError::Backup(failure) => {
                let mut map = serde_json::Map::new();
                map.insert("reason".to_string(), serde_json::json!(failure.reason()));
                if let Some(cause) = failure.cause() {
                    map.insert("cause".to_string(), serde_json::json!(cause));
                }
                if let Some(version) = failure.version() {
                    map.insert("version".to_string(), serde_json::json!(version));
                }
                ErrorPayload {
                    code: "BACKUP_ERROR",
                    message,
                    details: Some(serde_json::Value::Object(map)),
                }
            }
        };
        payload.serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_host_key_errors_with_structured_codes() {
        let untrusted = AppError::HostKeyUntrusted {
            host: "127.0.0.1".into(),
            port: 2222,
            key_type: "ssh-ed25519".into(),
            fingerprint: "SHA256:testfp".into(),
            known_key_types: vec!["rsa-sha2-512".into()],
        };
        let json = serde_json::to_value(&untrusted).unwrap();
        assert_eq!(json["code"], "HOST_KEY_UNTRUSTED");
        assert_eq!(json["details"]["fingerprint"], "SHA256:testfp");
        assert_eq!(json["details"]["knownKeyTypes"], serde_json::json!(["rsa-sha2-512"]));

        let changed = AppError::HostKeyChanged {
            host: "127.0.0.1".into(),
            port: 2222,
            key_type: "ssh-ed25519".into(),
            expected_fingerprint: "SHA256:old".into(),
            actual_fingerprint: "SHA256:new".into(),
        };
        let json = serde_json::to_value(&changed).unwrap();
        assert_eq!(json["code"], "HOST_KEY_CHANGED");
        assert_eq!(json["details"]["expectedFingerprint"], "SHA256:old");
        assert_eq!(json["details"]["actualFingerprint"], "SHA256:new");
    }

    #[test]
    fn serializes_auth_failures_with_reason_keys() {
        let json = serde_json::to_value(&AppError::AuthFailed(AuthFailure::InvalidCredentials)).unwrap();
        assert_eq!(json["code"], "AUTH_FAILED");
        assert_eq!(json["details"]["reason"], "invalid_credentials");
        assert!(json["details"].get("cause").is_none());

        let load_failed = AppError::AuthFailed(AuthFailure::PrivateKeyLoadFailed(
            "bad passphrase".into(),
        ));
        let json = serde_json::to_value(&load_failed).unwrap();
        assert_eq!(json["details"]["reason"], "private_key_load_failed");
        assert_eq!(json["details"]["cause"], "bad passphrase");

        // `?` conversions keep working for both payload types
        fn rejects() -> Result<(), AppError> {
            Err(PathRejection::DeleteRootRefused)?;
            Err(AuthFailure::PasswordRequired)?;
            Ok(())
        }
        assert!(matches!(rejects(), Err(AppError::InvalidPath(_))));
    }

    #[test]
    fn serializes_reasons_and_causes_for_actionable_errors() {
        let json = serde_json::to_value(&AppError::InvalidPath(PathRejection::InvalidFilename(
            "a/b".into(),
        )))
        .unwrap();
        assert_eq!(json["code"], "INVALID_PATH");
        assert_eq!(json["details"]["reason"], "invalid_filename");
        assert_eq!(json["details"]["name"], "a/b");

        let json = serde_json::to_value(&AppError::ConnectTimeout {
            host: "10.0.0.1".into(),
            port: 22,
            seconds: 20,
        })
        .unwrap();
        assert_eq!(json["code"], "CONNECT_TIMEOUT");
        assert_eq!(json["details"]["seconds"], 20);

        let json = serde_json::to_value(&AppError::FileExists("/var/www/a.txt".into())).unwrap();
        assert_eq!(json["code"], "FILE_EXISTS");
        assert_eq!(json["details"]["path"], "/var/www/a.txt");

        let json = serde_json::to_value(&AppError::Ssh("connection refused".into())).unwrap();
        assert_eq!(json["code"], "SSH_ERROR");
        assert_eq!(json["details"]["cause"], "connection refused");

        let json = serde_json::to_value(&AppError::SftpUnavailable).unwrap();
        assert_eq!(json["code"], "SFTP_UNAVAILABLE");
        assert!(json.get("details").is_none());

        let json = serde_json::to_value(&AppError::Backup(BackupFailure::UnsupportedVersion(9))).unwrap();
        assert_eq!(json["code"], "BACKUP_ERROR");
        assert_eq!(json["details"]["reason"], "unsupported_version");
        assert_eq!(json["details"]["version"], 9);

        let json = serde_json::to_value(&AppError::Backup(BackupFailure::WrongPassphrase)).unwrap();
        assert_eq!(json["code"], "BACKUP_ERROR");
        assert_eq!(json["details"]["reason"], "wrong_passphrase");

        let json = serde_json::to_value(&AppError::FileTooLargeToEdit {
            size: 5_000_000,
            max_bytes: 2_097_152,
        })
        .unwrap();
        assert_eq!(json["code"], "FILE_TOO_LARGE_TO_EDIT");
        assert_eq!(json["details"]["size"], 5_000_000);
        assert_eq!(json["details"]["maxBytes"], 2_097_152);

        let json =
            serde_json::to_value(&AppError::BinaryFileNotEditable("archive.tar.gz".into()))
                .unwrap();
        assert_eq!(json["code"], "BINARY_FILE_NOT_EDITABLE");
        assert_eq!(json["details"]["name"], "archive.tar.gz");
    }
}
