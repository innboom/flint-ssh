use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use aes_gcm::{
    aead::{Aead, Generate, Key, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroize;

use crate::error::{AppError, BackupFailure, PathRejection};
use crate::models::{
    AiProviderEntry, AiSettings, BackupBundle, BackupExportRequest, BackupExportResult,
    BackupImportRequest, BackupImportResult, BackupPreview, BackupSecretsPayload, CommandScope,
    CustomCommand, EncryptedBackupSecrets, ForwardKind, KnownHostEntry, PortForwardConfig, Project,
    ServerProfile, BACKUP_FORMAT, BACKUP_VERSION, LEGACY_BACKUP_FORMAT, LOCAL_PROFILE_ID,
};
use crate::storage::{infer_provider_id, now_rfc3339, write_bytes_atomic, Storage};

const KDF_PBKDF2_SHA256: &str = "pbkdf2-hmac-sha256";
const PBKDF2_ITERATIONS: u32 = 210_000;
const MAX_PBKDF2_ITERATIONS: u32 = 2_000_000;
const MAX_BACKUP_FILE_BYTES: u64 = 50 * 1024 * 1024;

fn validate_file_path(path: &str) -> Result<&Path, AppError> {
    if path.trim().is_empty() || path.contains('\0') {
        return Err(AppError::InvalidPath(PathRejection::EmptyOrNulPath));
    }
    Ok(Path::new(path))
}

/// Precomputes the inner and outer SHA-256 states for HMAC-SHA256 so repeated
/// PBKDF2 iterations avoid reallocating or re-hashing the key block.
fn hmac_sha256_states(key: &[u8]) -> (Sha256, Sha256) {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    key_block.zeroize();

    let mut inner = Sha256::new();
    inner.update(ipad);
    ipad.zeroize();

    let mut outer = Sha256::new();
    outer.update(opad);
    opad.zeroize();

    (inner, outer)
}

fn hmac_with_states(inner_base: &Sha256, outer_base: &Sha256, data: &[u8]) -> [u8; 32] {
    let mut inner = inner_base.clone();
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = outer_base.clone();
    outer.update(inner_hash);
    outer.finalize().into()
}

/// Derives a 256-bit key using RFC 2898 PBKDF2-HMAC-SHA256 (single 32-byte block).
fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let (inner_base, outer_base) = hmac_sha256_states(password);

    let mut inner = inner_base.clone();
    inner.update(salt);
    inner.update(1u32.to_be_bytes());
    let inner_hash = inner.finalize();

    let mut outer = outer_base.clone();
    outer.update(inner_hash);
    let mut u: [u8; 32] = outer.finalize().into();
    let mut t = u;

    for _ in 1..iterations {
        u = hmac_with_states(&inner_base, &outer_base, &u);
        for i in 0..32 {
            t[i] ^= u[i];
        }
    }
    u.zeroize();
    t
}

fn encrypt_secrets(
    payload: &BackupSecretsPayload,
    passphrase: &str,
) -> Result<EncryptedBackupSecrets, AppError> {
    let mut plaintext = serde_json::to_vec(payload)
        .map_err(|e| AppError::Backup(BackupFailure::InvalidData(e.to_string())))?;

    let mut salt_source = Key::<Aes256Gcm>::generate();
    let salt: [u8; 16] = salt_source.as_slice()[..16]
        .try_into()
        .expect("16-byte slice");
    salt_source.as_mut_slice().zeroize();
    let nonce = Nonce::generate();

    let mut key_bytes = pbkdf2_hmac_sha256(passphrase.as_bytes(), &salt, PBKDF2_ITERATIONS);
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key_bytes));
    key_bytes.zeroize();

    let ciphertext = cipher.encrypt(&nonce, plaintext.as_ref()).map_err(|_| {
        plaintext.zeroize();
        AppError::Backup(BackupFailure::InvalidData(
            "Failed to encrypt backup secrets".to_string(),
        ))
    });
    plaintext.zeroize();
    let ciphertext = ciphertext?;

    Ok(EncryptedBackupSecrets {
        kdf: KDF_PBKDF2_SHA256.to_string(),
        iterations: PBKDF2_ITERATIONS,
        salt_b64: BASE64.encode(salt),
        nonce_b64: BASE64.encode(nonce.as_slice()),
        ciphertext_b64: BASE64.encode(ciphertext),
    })
}

fn decrypt_secrets(
    encrypted: &EncryptedBackupSecrets,
    passphrase: &str,
) -> Result<BackupSecretsPayload, AppError> {
    if encrypted.kdf != KDF_PBKDF2_SHA256
        || encrypted.iterations == 0
        || encrypted.iterations > MAX_PBKDF2_ITERATIONS
    {
        return Err(AppError::Backup(BackupFailure::InvalidData(
            "Unsupported backup encryption parameters".to_string(),
        )));
    }

    let salt = BASE64
        .decode(encrypted.salt_b64.trim())
        .map_err(|_| AppError::Backup(BackupFailure::WrongPassphrase))?;
    let nonce_bytes = BASE64
        .decode(encrypted.nonce_b64.trim())
        .map_err(|_| AppError::Backup(BackupFailure::WrongPassphrase))?;
    let ciphertext = BASE64
        .decode(encrypted.ciphertext_b64.trim())
        .map_err(|_| AppError::Backup(BackupFailure::WrongPassphrase))?;

    let nonce = Nonce::try_from(nonce_bytes.as_slice())
        .map_err(|_| AppError::Backup(BackupFailure::WrongPassphrase))?;

    let mut key_bytes = pbkdf2_hmac_sha256(passphrase.as_bytes(), &salt, encrypted.iterations);
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key_bytes));
    key_bytes.zeroize();

    let mut plaintext = cipher
        .decrypt(&nonce, ciphertext.as_ref())
        .map_err(|_| AppError::Backup(BackupFailure::WrongPassphrase))?;

    let parsed = serde_json::from_slice::<BackupSecretsPayload>(&plaintext)
        .map_err(|_| AppError::Backup(BackupFailure::WrongPassphrase));
    plaintext.zeroize();
    parsed
}

fn normalize_ai_settings_for_export(storage: &Storage) -> Result<Option<AiSettings>, AppError> {
    if !storage.has_saved_ai_config() {
        return Ok(None);
    }
    let mut settings = storage.get_ai_settings()?;
    if settings.providers.is_empty() {
        let active_id = settings
            .active_provider
            .clone()
            .unwrap_or_else(|| infer_provider_id(&settings.base_url).to_string());
        settings.active_provider = Some(active_id.clone());
        settings.providers.push(AiProviderEntry {
            id: active_id,
            base_url: settings.base_url.clone(),
            model: settings.model.clone(),
            models: Vec::new(),
        });
    }
    Ok(Some(settings))
}

pub fn export_backup(
    storage: &Storage,
    req: &BackupExportRequest,
) -> Result<BackupExportResult, AppError> {
    let path = validate_file_path(&req.file_path)?;

    let passphrase = if req.include_secrets {
        let p = req
            .passphrase
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or(AppError::Backup(BackupFailure::PassphraseRequired))?;
        Some(p)
    } else {
        None
    };

    let profiles: Vec<ServerProfile> = storage
        .list_profiles()?
        .into_iter()
        .filter(|p| !p.is_local && p.id != LOCAL_PROFILE_ID)
        .collect();
    let projects = storage.list_projects()?;
    let custom_commands = storage.list_custom_commands()?;
    let known_hosts = storage.list_known_hosts()?;
    let settings = Some(storage.get_settings()?);
    let ai_settings = normalize_ai_settings_for_export(storage)?;

    let mut secret_count = 0usize;
    let encrypted_secrets = if let Some(passphrase) = passphrase {
        let mut payload = BackupSecretsPayload::default();

        for profile in &profiles {
            if let Some(secret) = storage.get_secret(&profile.id)? {
                if !secret.is_empty() {
                    payload.profile_secrets.insert(profile.id.clone(), secret);
                }
            }
            if let Some(ai_secret) = storage.get_ai_secret(&profile.id)? {
                if !ai_secret.is_empty() {
                    payload
                        .profile_ai_secrets
                        .insert(profile.id.clone(), ai_secret);
                }
            }
        }

        if let Some(ref ai) = ai_settings {
            let legacy_id = infer_provider_id(&ai.base_url);
            for provider in &ai.providers {
                if let Some(key) =
                    storage.ai_provider_api_key(&provider.id, provider.id == legacy_id)?
                {
                    if !key.trim().is_empty() {
                        payload.ai_provider_keys.insert(provider.id.clone(), key);
                    }
                }
            }
        }

        secret_count = payload.profile_secrets.len()
            + payload.profile_ai_secrets.len()
            + payload.ai_provider_keys.len();

        Some(encrypt_secrets(&payload, passphrase)?)
    } else {
        None
    };

    let ai_provider_count = ai_settings.as_ref().map_or(0, |a| a.providers.len());

    let bundle = BackupBundle {
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        exported_at: now_rfc3339(),
        encrypted: encrypted_secrets.is_some(),
        profiles,
        projects,
        custom_commands,
        known_hosts,
        settings,
        ai_settings,
        encrypted_secrets,
    };

    let bytes = serde_json::to_vec_pretty(&bundle)
        .map_err(|e| AppError::Backup(BackupFailure::InvalidData(e.to_string())))?;
    write_bytes_atomic(path, &bytes)?;

    Ok(BackupExportResult {
        profile_count: bundle.profiles.len(),
        project_count: bundle.projects.len(),
        command_count: bundle.custom_commands.len(),
        known_host_count: bundle.known_hosts.len(),
        ai_provider_count,
        secret_count,
        encrypted: bundle.encrypted,
    })
}

fn read_and_validate_bundle(file_path: &str) -> Result<BackupBundle, AppError> {
    let path = validate_file_path(file_path)?;
    let meta = fs::metadata(path)?;
    if meta.len() > MAX_BACKUP_FILE_BYTES {
        return Err(AppError::Backup(BackupFailure::InvalidData(
            "Backup file exceeds maximum supported size".to_string(),
        )));
    }
    let content = fs::read_to_string(path)?;
    let bundle: BackupBundle = serde_json::from_str(&content)
        .map_err(|_| AppError::Backup(BackupFailure::InvalidFormat))?;

    if bundle.format != BACKUP_FORMAT && bundle.format != LEGACY_BACKUP_FORMAT {
        return Err(AppError::Backup(BackupFailure::InvalidFormat));
    }
    if bundle.version != BACKUP_VERSION {
        return Err(AppError::Backup(BackupFailure::UnsupportedVersion(
            bundle.version,
        )));
    }
    if bundle.encrypted && bundle.encrypted_secrets.is_none() {
        return Err(AppError::Backup(BackupFailure::InvalidData(
            "Encrypted backup is missing secrets payload".to_string(),
        )));
    }
    Ok(bundle)
}

pub fn inspect_backup(file_path: &str) -> Result<BackupPreview, AppError> {
    let bundle = read_and_validate_bundle(file_path)?;
    let profile_count = bundle
        .profiles
        .iter()
        .filter(|p| !p.is_local && p.id != LOCAL_PROFILE_ID)
        .count();
    let ai_provider_count = bundle.ai_settings.as_ref().map_or(0, |ai| {
        let sanitized = ai.clone().sanitized();
        if sanitized.providers.is_empty() {
            1
        } else {
            sanitized.providers.len()
        }
    });

    Ok(BackupPreview {
        version: bundle.version,
        exported_at: bundle.exported_at,
        encrypted: bundle.encrypted,
        profile_count,
        project_count: bundle.projects.len(),
        command_count: bundle.custom_commands.len(),
        known_host_count: bundle.known_hosts.len(),
        has_settings: bundle.settings.is_some(),
        has_ai_settings: bundle.ai_settings.is_some(),
        ai_provider_count,
    })
}

fn sanitize_imported_forwards(rules: Vec<PortForwardConfig>) -> Vec<PortForwardConfig> {
    let mut normalized = Vec::new();
    for rule in rules.into_iter().take(50) {
        let bind_host = rule.bind_host.trim().to_string();
        if bind_host.is_empty() {
            continue;
        }
        let target_host = rule
            .target_host
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(ToString::to_string);
        let target_port = rule.target_port.filter(|port| *port > 0);
        if matches!(rule.kind, ForwardKind::Local | ForwardKind::Remote)
            && (target_host.is_none() || target_port.is_none())
        {
            continue;
        }
        normalized.push(PortForwardConfig {
            id: Uuid::new_v4().to_string(),
            kind: rule.kind,
            bind_host,
            bind_port: rule.bind_port,
            target_host: if rule.kind == ForwardKind::Dynamic {
                None
            } else {
                target_host
            },
            target_port: if rule.kind == ForwardKind::Dynamic {
                None
            } else {
                target_port
            },
        });
    }
    normalized
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

pub fn import_backup(
    storage: &Storage,
    req: &BackupImportRequest,
) -> Result<BackupImportResult, AppError> {
    let bundle = read_and_validate_bundle(&req.file_path)?;

    // Decrypt upfront before mutating any persisted data so a wrong passphrase
    // never leaves partial changes behind.
    let secrets = if bundle.encrypted && !req.skip_secrets {
        let passphrase = req
            .passphrase
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or(AppError::Backup(BackupFailure::PassphraseRequired))?;
        let encrypted = bundle
            .encrypted_secrets
            .as_ref()
            .ok_or_else(|| AppError::Backup(BackupFailure::InvalidData("Missing secrets".into())))?;
        decrypt_secrets(encrypted, passphrase)?
    } else {
        BackupSecretsPayload::default()
    };

    let mut secrets_imported = 0usize;

    // 1. Append all remote servers as new profiles with fresh IDs.
    let mut id_map: HashMap<String, String> = HashMap::new();
    let mut new_profiles: Vec<ServerProfile> = Vec::new();
    let mut pending_login_secrets: Vec<(String, String)> = Vec::new();
    let mut pending_ai_secrets: Vec<(String, String)> = Vec::new();

    for raw in bundle.profiles {
        if raw.is_local || raw.id == LOCAL_PROFILE_ID {
            continue;
        }
        let name = raw.name.trim().to_string();
        let host = raw.host.trim().to_string();
        let username = raw.username.trim().to_string();
        if name.is_empty() || host.is_empty() || username.is_empty() {
            continue;
        }

        let new_id = Uuid::new_v4().to_string();
        if !raw.id.trim().is_empty() {
            id_map.insert(raw.id.clone(), new_id.clone());
        }

        let login_secret = secrets
            .profile_secrets
            .get(&raw.id)
            .filter(|s| !s.is_empty())
            .cloned();
        let has_login_secret = login_secret.is_some();
        if let Some(sec) = login_secret {
            pending_login_secrets.push((new_id.clone(), sec));
        }

        if let Some(ai_sec) = secrets
            .profile_ai_secrets
            .get(&raw.id)
            .filter(|s| !s.is_empty())
            .cloned()
        {
            pending_ai_secrets.push((new_id.clone(), ai_sec));
        }

        new_profiles.push(ServerProfile {
            id: new_id,
            name,
            host,
            port: if raw.port == 0 { 22 } else { raw.port },
            username,
            auth_type: raw.auth_type,
            private_key_path: raw
                .private_key_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            save_secret: has_login_secret,
            ai_share_account: raw.ai_share_account,
            ai_username: raw.ai_username.trim().to_string(),
            port_forwards: sanitize_imported_forwards(raw.port_forwards),
            is_local: false,
        });
    }

    let servers_added = new_profiles.len();
    for (profile_id, sec) in pending_login_secrets {
        storage.set_secret(&profile_id, &sec)?;
        secrets_imported += 1;
    }
    for (profile_id, ai_sec) in pending_ai_secrets {
        storage.set_ai_secret(&profile_id, &ai_sec)?;
        secrets_imported += 1;
    }
    if !new_profiles.is_empty() {
        storage.append_profiles(new_profiles)?;
    }

    // 2. Append projects as new entries, remapping server IDs to the newly added servers.
    let mut new_projects: Vec<Project> = Vec::new();
    for raw in bundle.projects {
        let name = truncate_chars(raw.name.trim(), 80);
        if name.is_empty() {
            continue;
        }
        let mut server_ids: Vec<String> = Vec::new();
        for old_sid in raw.server_ids {
            let mapped = if old_sid == LOCAL_PROFILE_ID {
                Some(LOCAL_PROFILE_ID.to_string())
            } else {
                id_map.get(&old_sid).cloned()
            };
            if let Some(sid) = mapped {
                if !server_ids.contains(&sid) {
                    server_ids.push(sid);
                }
            }
        }
        new_projects.push(Project {
            id: Uuid::new_v4().to_string(),
            name,
            server_ids,
            created_at: String::new(),
            updated_at: String::new(),
        });
    }
    let projects_added = new_projects.len();
    if !new_projects.is_empty() {
        storage.append_projects(new_projects)?;
    }

    // 3. Append custom commands as new entries, remapping server-scoped targets.
    let mut new_commands: Vec<CustomCommand> = Vec::new();
    for raw in bundle.custom_commands {
        let command = raw.command.trim().to_string();
        if command.is_empty()
            || command.contains('\n')
            || command.contains('\r')
            || command.contains('\0')
            || command.chars().count() > 4000
        {
            continue;
        }
        let alias_clean = raw
            .alias
            .replace(['\r', '\n', '\0'], " ")
            .trim()
            .to_string();
        let alias = truncate_chars(&alias_clean, 80);

        let server_ids = match raw.scope {
            CommandScope::Global => Vec::new(),
            CommandScope::Server => {
                let mut mapped_ids: Vec<String> = Vec::new();
                for old_sid in raw.server_ids {
                    let mapped = if old_sid == LOCAL_PROFILE_ID {
                        Some(LOCAL_PROFILE_ID.to_string())
                    } else {
                        id_map.get(&old_sid).cloned()
                    };
                    if let Some(sid) = mapped {
                        if !mapped_ids.contains(&sid) {
                            mapped_ids.push(sid);
                        }
                    }
                }
                if mapped_ids.is_empty() {
                    continue;
                }
                mapped_ids
            }
        };

        new_commands.push(CustomCommand {
            id: Uuid::new_v4().to_string(),
            alias,
            command,
            scope: raw.scope,
            server_ids,
            created_at: String::new(),
            updated_at: String::new(),
        });
    }
    let commands_added = new_commands.len();
    if !new_commands.is_empty() {
        storage.append_custom_commands(new_commands)?;
    }

    // 4. Append only unknown (hostPort, keyType) fingerprints; existing trust is never overwritten.
    let valid_hosts: Vec<KnownHostEntry> = bundle
        .known_hosts
        .into_iter()
        .filter(|h| {
            !h.host_port.trim().is_empty()
                && !h.key_type.trim().is_empty()
                && !h.fingerprint.trim().is_empty()
        })
        .collect();
    let known_hosts_added = if valid_hosts.is_empty() {
        0
    } else {
        storage.append_known_hosts(valid_hosts)?
    };

    // 5. App settings: apply if local has none yet or overwrite_settings is checked.
    let mut settings_applied = false;
    if let Some(imported_settings) = bundle.settings {
        if req.overwrite_settings || !storage.has_saved_settings() {
            storage.save_settings(imported_settings)?;
            settings_applied = true;
        }
    }

    // 6. AI settings & provider API keys.
    let mut ai_settings_applied = false;
    let mut ai_providers_added = 0usize;

    if let Some(raw_ai) = bundle.ai_settings {
        let mut imported_ai = raw_ai.sanitized();
        if imported_ai.providers.is_empty() {
            let active_id = imported_ai
                .active_provider
                .clone()
                .unwrap_or_else(|| infer_provider_id(&imported_ai.base_url).to_string());
            imported_ai.active_provider = Some(active_id.clone());
            imported_ai.providers.push(AiProviderEntry {
                id: active_id,
                base_url: imported_ai.base_url.clone(),
                model: imported_ai.model.clone(),
                models: Vec::new(),
            });
        }

        let local_had_ai = storage.has_saved_ai_config();
        let mut local_ai = storage.get_ai_settings()?;
        if local_had_ai && local_ai.providers.is_empty() {
            let legacy_id = local_ai
                .active_provider
                .clone()
                .unwrap_or_else(|| infer_provider_id(&local_ai.base_url).to_string());
            local_ai.providers.push(AiProviderEntry {
                id: legacy_id,
                base_url: local_ai.base_url.clone(),
                model: local_ai.model.clone(),
                models: Vec::new(),
            });
        }
        let local_provider_ids: HashSet<String> =
            local_ai.providers.iter().map(|p| p.id.clone()).collect();
        let local_legacy_id = infer_provider_id(&local_ai.base_url).to_string();

        if req.overwrite_settings || !local_had_ai {
            let mut merged_providers: Vec<AiProviderEntry> = Vec::new();
            let mut seen_ids: HashSet<String> = HashSet::new();

            for entry in &imported_ai.providers {
                if seen_ids.insert(entry.id.clone()) {
                    if !local_provider_ids.contains(&entry.id) {
                        ai_providers_added += 1;
                    }
                    merged_providers.push(entry.clone());
                }
            }
            for entry in local_ai.providers {
                if seen_ids.insert(entry.id.clone()) {
                    merged_providers.push(entry);
                }
            }

            let next_active = imported_ai
                .active_provider
                .clone()
                .or_else(|| merged_providers.first().map(|p| p.id.clone()));

            storage.save_ai_settings_full(AiSettings {
                base_url: imported_ai.base_url.clone(),
                model: imported_ai.model.clone(),
                active_provider: next_active,
                providers: merged_providers,
            })?;
            ai_settings_applied = true;

            for (provider_id, key) in &secrets.ai_provider_keys {
                if key.trim().is_empty() {
                    continue;
                }
                let already_has_key = storage
                    .has_ai_provider_api_key(provider_id, provider_id == &local_legacy_id);
                if req.overwrite_settings || !already_has_key {
                    storage.set_ai_provider_api_key(provider_id, key)?;
                    secrets_imported += 1;
                }
            }
        } else {
            // Preserve existing active AI settings; only append missing providers & missing keys.
            for entry in &imported_ai.providers {
                if !local_provider_ids.contains(&entry.id)
                    && storage
                        .upsert_ai_provider(
                            &entry.id,
                            &entry.base_url,
                            &entry.model,
                            Some(entry.models.clone()),
                            false,
                        )
                        .is_ok()
                {
                    ai_providers_added += 1;
                }
                if let Some(key) = secrets.ai_provider_keys.get(&entry.id) {
                    if !key.trim().is_empty()
                        && !storage
                            .has_ai_provider_api_key(&entry.id, entry.id == local_legacy_id)
                    {
                        storage.set_ai_provider_api_key(&entry.id, key)?;
                        secrets_imported += 1;
                    }
                }
            }
        }
    }

    Ok(BackupImportResult {
        servers_added,
        projects_added,
        commands_added,
        known_hosts_added,
        secrets_imported,
        ai_providers_added,
        settings_applied,
        ai_settings_applied,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AppSettings, AuthType, ForwardKind, PortForwardConfig, TerminalSettings};
    use std::path::PathBuf;

    fn temp_dir(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pbkdf2_matches_rfc6070_vectors() {
        let key1 = pbkdf2_hmac_sha256(b"password", b"salt", 1);
        assert_eq!(
            hex_encode(&key1),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );

        let key4096 = pbkdf2_hmac_sha256(b"password", b"salt", 4096);
        assert_eq!(
            hex_encode(&key4096),
            "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"
        );
    }

    fn hex_encode(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn export_and_import_without_secrets_appends_as_new_and_remaps_ids() {
        let src_dir = temp_dir("flux-bk-src");
        let dst_dir = temp_dir("flux-bk-dst");
        let backup_file = src_dir.join("backup.json");

        let src = Storage::new(src_dir.clone()).unwrap();
        let profile = ServerProfile {
            id: "srv-old-1".into(),
            name: "Web-01".into(),
            host: "10.0.0.10".into(),
            port: 2222,
            username: "ubuntu".into(),
            auth_type: AuthType::Password,
            private_key_path: None,
            save_secret: true,
            ai_share_account: true,
            ai_username: String::new(),
            port_forwards: vec![PortForwardConfig {
                id: "fwd-old-1".into(),
                kind: ForwardKind::Local,
                bind_host: "127.0.0.1".into(),
                bind_port: 8080,
                target_host: Some("127.0.0.1".into()),
                target_port: Some(80),
            }],
            is_local: false,
        };
        src.upsert_profile(profile).unwrap();
        src.set_secret("srv-old-1", "top-secret-password").unwrap();

        src.upsert_project(Project {
            id: "proj-old-1".into(),
            name: "Prod App".into(),
            server_ids: vec!["srv-old-1".into(), LOCAL_PROFILE_ID.into()],
            created_at: String::new(),
            updated_at: String::new(),
        })
        .unwrap();

        src.upsert_custom_command(CustomCommand {
            id: "cmd-old-1".into(),
            alias: "logs".into(),
            command: "tail -n 100 /var/log/syslog".into(),
            scope: CommandScope::Server,
            server_ids: vec!["srv-old-1".into()],
            created_at: String::new(),
            updated_at: String::new(),
        })
        .unwrap();

        src.upsert_known_host(KnownHostEntry {
            host_port: "10.0.0.10:2222".into(),
            key_type: "ssh-ed25519".into(),
            fingerprint: "SHA256:newfp".into(),
            trusted_at: "2026-12-01T00:00:00Z".into(),
        })
        .unwrap();

        src.save_settings(AppSettings {
            theme: "light".into(),
            locale: Some("en-US".into()),
            ai_permission: "smart".into(),
            auto_check_updates: true,
            terminal: TerminalSettings::default(),
        })
        .unwrap();

        src.upsert_ai_provider("openai", "https://api.openai.com/v1", "gpt-4.1", None, true)
            .unwrap();
        src.set_ai_provider_api_key("openai", "sk-secret-openai").unwrap();

        let export_res = export_backup(
            &src,
            &BackupExportRequest {
                file_path: backup_file.to_string_lossy().into_owned(),
                include_secrets: false,
                passphrase: None,
            },
        )
        .unwrap();
        assert!(!export_res.encrypted);
        assert_eq!(export_res.profile_count, 1);
        assert_eq!(export_res.project_count, 1);
        assert_eq!(export_res.command_count, 1);
        assert_eq!(export_res.known_host_count, 1);
        assert_eq!(export_res.secret_count, 0);

        let raw_json = fs::read_to_string(&backup_file).unwrap();
        assert!(!raw_json.contains("top-secret-password"));
        assert!(!raw_json.contains("sk-secret-openai"));

        // Destination already has a server, project, and trusted host for the same host+type.
        let dst = Storage::new(dst_dir.clone()).unwrap();
        dst.upsert_profile(ServerProfile {
            id: "existing-srv".into(),
            name: "Existing".into(),
            host: "10.0.0.99".into(),
            port: 22,
            username: "root".into(),
            auth_type: AuthType::Password,
            private_key_path: None,
            save_secret: false,
            ai_share_account: true,
            ai_username: String::new(),
            port_forwards: vec![],
            is_local: false,
        })
        .unwrap();
        dst.upsert_known_host(KnownHostEntry {
            host_port: "10.0.0.10:2222".into(),
            key_type: "ssh-ed25519".into(),
            fingerprint: "SHA256:existing-trusted".into(),
            trusted_at: "2026-11-01T00:00:00Z".into(),
        })
        .unwrap();
        dst.save_settings(AppSettings {
            theme: "dark".into(),
            ..AppSettings::default()
        })
        .unwrap();

        let preview = inspect_backup(&backup_file.to_string_lossy()).unwrap();
        assert!(!preview.encrypted);
        assert_eq!(preview.profile_count, 1);
        assert!(preview.has_settings);
        assert!(preview.has_ai_settings);

        let imp = import_backup(
            &dst,
            &BackupImportRequest {
                file_path: backup_file.to_string_lossy().into_owned(),
                passphrase: None,
                skip_secrets: false,
                overwrite_settings: false,
            },
        )
        .unwrap();

        assert_eq!(imp.servers_added, 1);
        assert_eq!(imp.projects_added, 1);
        assert_eq!(imp.commands_added, 1);
        assert_eq!(imp.known_hosts_added, 0); // Existing (hostPort, keyType) was preserved
        assert!(!imp.settings_applied);
        assert!(imp.ai_settings_applied); // dst had no saved AI config yet

        let dst_profiles = dst.list_profiles().unwrap();
        assert_eq!(dst_profiles.len(), 3); // __local__ + Existing + Web-01
        let imported_srv = dst_profiles.iter().find(|p| p.name == "Web-01").unwrap();
        assert_ne!(imported_srv.id, "srv-old-1");
        assert!(!imported_srv.save_secret); // No secret imported

        let dst_projects = dst.list_projects().unwrap();
        assert_eq!(dst_projects.len(), 1);
        assert_ne!(dst_projects[0].id, "proj-old-1");
        assert_eq!(
            dst_projects[0].server_ids,
            vec![imported_srv.id.clone(), LOCAL_PROFILE_ID.to_string()]
        );

        let dst_cmds = dst.list_custom_commands().unwrap();
        assert_eq!(dst_cmds.len(), 1);
        assert_eq!(dst_cmds[0].server_ids, vec![imported_srv.id.clone()]);

        // Existing host fingerprint stayed untouched
        let kh = dst.known_hosts_for("10.0.0.10:2222").unwrap();
        assert_eq!(kh[0].fingerprint, "SHA256:existing-trusted");
        // Existing app settings stayed untouched
        assert_eq!(dst.get_settings().unwrap().theme, "dark");

        let _ = fs::remove_dir_all(src_dir);
        let _ = fs::remove_dir_all(dst_dir);
    }

    #[test]
    fn encrypted_export_roundtrips_secrets_and_rejects_wrong_passphrase() {
        let src_dir = temp_dir("flux-bk-enc-src");
        let dst_dir = temp_dir("flux-bk-enc-dst");
        let backup_file = src_dir.join("encrypted-backup.json");

        let src = Storage::new(src_dir.clone()).unwrap();
        src.upsert_profile(ServerProfile {
            id: "srv-enc-1".into(),
            name: "DB-01".into(),
            host: "10.0.1.5".into(),
            port: 22,
            username: "dba".into(),
            auth_type: AuthType::Password,
            private_key_path: None,
            save_secret: true,
            ai_share_account: false,
            ai_username: "ai-ro".into(),
            port_forwards: vec![],
            is_local: false,
        })
        .unwrap();
        src.set_secret("srv-enc-1", "db-login-pw").unwrap();
        src.set_ai_secret("srv-enc-1", "ai-ro-pw").unwrap();
        src.upsert_ai_provider("deepseek", "https://api.deepseek.com/v1", "deepseek-chat", None, true)
            .unwrap();
        src.set_ai_provider_api_key("deepseek", "sk-ds-12345").unwrap();

        let export_res = export_backup(
            &src,
            &BackupExportRequest {
                file_path: backup_file.to_string_lossy().into_owned(),
                include_secrets: true,
                passphrase: Some("my-strong-passphrase".into()),
            },
        )
        .unwrap();
        assert!(export_res.encrypted);
        assert_eq!(export_res.secret_count, 3);

        let raw_json = fs::read_to_string(&backup_file).unwrap();
        assert!(!raw_json.contains("db-login-pw"));
        assert!(!raw_json.contains("ai-ro-pw"));
        assert!(!raw_json.contains("sk-ds-12345"));

        let dst = Storage::new(dst_dir.clone()).unwrap();

        // Wrong passphrase must fail without modifying destination
        let err = import_backup(
            &dst,
            &BackupImportRequest {
                file_path: backup_file.to_string_lossy().into_owned(),
                passphrase: Some("wrong-passphrase".into()),
                skip_secrets: false,
                overwrite_settings: false,
            },
        )
        .unwrap_err();
        assert!(matches!(err, AppError::Backup(BackupFailure::WrongPassphrase)));
        assert_eq!(dst.list_profiles().unwrap().len(), 1); // only __local__

        // Correct passphrase restores profiles + all encrypted secrets under new IDs
        let ok = import_backup(
            &dst,
            &BackupImportRequest {
                file_path: backup_file.to_string_lossy().into_owned(),
                passphrase: Some("my-strong-passphrase".into()),
                skip_secrets: false,
                overwrite_settings: false,
            },
        )
        .unwrap();
        assert_eq!(ok.servers_added, 1);
        assert_eq!(ok.secrets_imported, 3);

        let dst_profiles = dst.list_profiles().unwrap();
        let imported = dst_profiles.iter().find(|p| p.name == "DB-01").unwrap();
        assert!(imported.save_secret);
        assert_eq!(
            dst.get_secret(&imported.id).unwrap().as_deref(),
            Some("db-login-pw")
        );
        assert_eq!(
            dst.get_ai_secret(&imported.id).unwrap().as_deref(),
            Some("ai-ro-pw")
        );
        assert_eq!(
            dst.ai_provider_api_key("deepseek", false)
                .unwrap()
                .as_deref(),
            Some("sk-ds-12345")
        );

        let _ = fs::remove_dir_all(src_dir);
        let _ = fs::remove_dir_all(dst_dir);
    }
}
