use std::sync::Arc;

use russh::keys::HashAlg;
use time::format_description::well_known::Rfc3339;

use crate::error::AppError;
use crate::models::KnownHostEntry;
use crate::storage::Storage;

pub fn format_host_port(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    if trimmed.contains(':') && !trimmed.starts_with('[') {
        format!("[{trimmed}]:{port}")
    } else {
        format!("{trimmed}:{port}")
    }
}

pub fn extract_key_info(
    server_public_key: &russh::keys::PublicKeyOrCertificate,
) -> (String, String) {
    let pk = server_public_key.public_key();
    let key_type = pk.algorithm().as_str().to_string();
    let fingerprint = pk.fingerprint(HashAlg::Sha256).to_string();
    (key_type, fingerprint)
}

/// Trust-on-first-use check for one host key. Fingerprints are tracked per
/// host *and* key algorithm, so a server that negotiates a different algorithm
/// is not mistaken for a key change.
pub fn verify_host_key(
    storage: &Arc<Storage>,
    host: &str,
    port: u16,
    key_type: &str,
    fingerprint: &str,
    trusted_fingerprint: Option<&str>,
    replace_host_key: bool,
) -> Result<(), AppError> {
    let host_port = format_host_port(host, port);
    let known = storage.known_hosts_for(&host_port)?;
    let existing = known.iter().find(|entry| entry.key_type == key_type);
    // A known host presenting an algorithm it never used before deserves extra scrutiny
    let other_key_types: Vec<String> = known
        .iter()
        .filter(|entry| entry.key_type != key_type)
        .map(|entry| entry.key_type.clone())
        .collect();

    match existing {
        Some(entry) if entry.fingerprint == fingerprint => Ok(()),
        Some(entry) => {
            if replace_host_key && trusted_fingerprint == Some(fingerprint) {
                let now = trusted_now();
                storage.upsert_known_host(KnownHostEntry {
                    host_port,
                    key_type: key_type.to_string(),
                    fingerprint: fingerprint.to_string(),
                    trusted_at: now,
                })?;
                Ok(())
            } else {
                Err(AppError::HostKeyChanged {
                    host: host.to_string(),
                    port,
                    key_type: key_type.to_string(),
                    expected_fingerprint: entry.fingerprint.clone(),
                    actual_fingerprint: fingerprint.to_string(),
                })
            }
        }
        None => {
            if trusted_fingerprint == Some(fingerprint) {
                let now = trusted_now();
                storage.upsert_known_host(KnownHostEntry {
                    host_port,
                    key_type: key_type.to_string(),
                    fingerprint: fingerprint.to_string(),
                    trusted_at: now,
                })?;
                Ok(())
            } else {
                Err(AppError::HostKeyUntrusted {
                    host: host.to_string(),
                    port,
                    key_type: key_type.to_string(),
                    fingerprint: fingerprint.to_string(),
                    known_key_types: other_key_types,
                })
            }
        }
    }
}

fn trusted_now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "unknown".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn temp_storage() -> (Arc<Storage>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("flux-ssh-hk-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        (Arc::new(Storage::new(dir.clone()).unwrap()), dir)
    }

    #[test]
    fn host_key_tofu_and_mismatch_flow() {
        let (storage, dir) = temp_storage();

        // 1. Unknown host without approval -> HostKeyUntrusted
        let err = verify_host_key(
            &storage,
            "10.0.0.5",
            22,
            "ssh-ed25519",
            "SHA256:fp1",
            None,
            false,
        )
        .unwrap_err();
        assert!(matches!(err, AppError::HostKeyUntrusted { .. }));

        // 2. Unknown host with matching trusted_fingerprint -> saved and accepted
        verify_host_key(
            &storage,
            "10.0.0.5",
            22,
            "ssh-ed25519",
            "SHA256:fp1",
            Some("SHA256:fp1"),
            false,
        )
        .unwrap();

        // 3. Subsequent connect with same fingerprint -> auto-accepted
        verify_host_key(
            &storage,
            "10.0.0.5",
            22,
            "ssh-ed25519",
            "SHA256:fp1",
            None,
            false,
        )
        .unwrap();

        // 4. Changed fingerprint without replace_host_key -> HostKeyChanged
        let err = verify_host_key(
            &storage,
            "10.0.0.5",
            22,
            "ssh-ed25519",
            "SHA256:fp2",
            Some("SHA256:fp2"),
            false,
        )
        .unwrap_err();
        assert!(matches!(err, AppError::HostKeyChanged { .. }));

        // 5. Explicit replace_host_key with matching fingerprint -> updated and accepted
        verify_host_key(
            &storage,
            "10.0.0.5",
            22,
            "ssh-ed25519",
            "SHA256:fp2",
            Some("SHA256:fp2"),
            true,
        )
        .unwrap();

        let stored = storage.known_hosts_for("10.0.0.5:22").unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].fingerprint, "SHA256:fp2");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_different_key_algorithm_is_not_a_key_change() {
        let (storage, dir) = temp_storage();
        verify_host_key(
            &storage,
            "example.com",
            22,
            "ssh-ed25519",
            "SHA256:ed",
            Some("SHA256:ed"),
            false,
        )
        .unwrap();

        // The same host now negotiates RSA: a first trust decision for that
        // algorithm, not a MITM warning about the ed25519 key.
        let err = verify_host_key(
            &storage,
            "example.com",
            22,
            "rsa-sha2-512",
            "SHA256:rsa",
            None,
            false,
        )
        .unwrap_err();
        match err {
            // The prompt can warn that other algorithms are already trusted
            AppError::HostKeyUntrusted {
                known_key_types, ..
            } => assert_eq!(known_key_types, vec!["ssh-ed25519".to_string()]),
            other => panic!("expected HostKeyUntrusted, got {other:?}"),
        }

        verify_host_key(
            &storage,
            "example.com",
            22,
            "rsa-sha2-512",
            "SHA256:rsa",
            Some("SHA256:rsa"),
            false,
        )
        .unwrap();
        // Both keys stay trusted side by side, and either one still verifies
        for key_type in ["ssh-ed25519", "rsa-sha2-512"] {
            let fingerprint = storage
                .known_hosts_for("example.com:22")
                .unwrap()
                .into_iter()
                .find(|entry| entry.key_type == key_type)
                .unwrap()
                .fingerprint;
            verify_host_key(
                &storage,
                "example.com",
                22,
                key_type,
                &fingerprint,
                None,
                false,
            )
            .unwrap();
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn formats_ipv4_and_ipv6_host_ports() {
        assert_eq!(format_host_port("127.0.0.1", 22), "127.0.0.1:22");
        assert_eq!(format_host_port("::1", 2222), "[::1]:2222");
        assert_eq!(format_host_port("[::1]", 2222), "[::1]:2222");
    }
}
