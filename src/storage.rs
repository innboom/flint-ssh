use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use aes_gcm::{
    aead::{Aead, Generate, Key, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroize;

use crate::error::AppError;
use crate::models::{
    local_server_profile, AiSettings, AppSettings, ChatSession, ChatSessionSummary, CustomCommand,
    KnownHostEntry, Project, ServerProfile, TerminalSettings, LOCAL_PROFILE_ID,
};

const KEYRING_SERVICE: &str = "flint-ssh";
const LEGACY_KEYRING_SERVICE: &str = "flux-ssh";
/// Reserved secret id for the AI provider key; profiles use UUIDs.
const AI_API_KEY_SECRET_ID: &str = "ai:api-key";
#[cfg_attr(debug_assertions, allow(dead_code))]
const VAULT_MASTER_KEY_ACCOUNT: &str = "vault-master-key";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EncryptedSecret {
    nonce_b64: String,
    ciphertext_b64: String,
}

pub struct Storage {
    app_data_dir: PathBuf,
    profiles_lock: Mutex<()>,
    known_hosts_lock: Mutex<()>,
    secrets_lock: Mutex<()>,
    settings_lock: Mutex<()>,
    projects_lock: Mutex<()>,
    chats_lock: Mutex<()>,
    commands_lock: Mutex<()>,
}

fn with_local_profile(mut profiles: Vec<ServerProfile>) -> Vec<ServerProfile> {
    profiles.retain(|p| p.id != LOCAL_PROFILE_ID);
    let mut result = Vec::with_capacity(profiles.len() + 1);
    result.push(local_server_profile());
    result.extend(profiles);
    result
}

impl Storage {
    pub fn new(app_data_dir: PathBuf) -> Result<Self, AppError> {
        fs::create_dir_all(&app_data_dir)?;
        Ok(Self {
            app_data_dir,
            profiles_lock: Mutex::new(()),
            known_hosts_lock: Mutex::new(()),
            secrets_lock: Mutex::new(()),
            settings_lock: Mutex::new(()),
            projects_lock: Mutex::new(()),
            chats_lock: Mutex::new(()),
            commands_lock: Mutex::new(()),
        })
    }

    fn profiles_path(&self) -> PathBuf {
        self.app_data_dir.join("profiles.json")
    }

    fn known_hosts_path(&self) -> PathBuf {
        self.app_data_dir.join("known_hosts.json")
    }

    fn secrets_vault_path(&self) -> PathBuf {
        self.app_data_dir.join("secrets.vault.json")
    }

    fn vault_key_path(&self) -> PathBuf {
        self.app_data_dir.join(".vault.key")
    }

    fn settings_path(&self) -> PathBuf {
        self.app_data_dir.join("settings.json")
    }

    fn ai_config_path(&self) -> PathBuf {
        self.app_data_dir.join("ai_config.json")
    }

    fn projects_path(&self) -> PathBuf {
        self.app_data_dir.join("projects.json")
    }

    fn chats_path(&self) -> PathBuf {
        self.app_data_dir.join("chats.json")
    }

    fn custom_commands_path(&self) -> PathBuf {
        self.app_data_dir.join("custom_commands.json")
    }

    pub fn list_profiles(&self) -> Result<Vec<ServerProfile>, AppError> {
        let _guard = self.profiles_lock.lock().unwrap();
        let profiles: Vec<ServerProfile> = read_json_list(&self.profiles_path())?;
        Ok(with_local_profile(profiles))
    }

    pub fn upsert_profile(&self, mut profile: ServerProfile) -> Result<Vec<ServerProfile>, AppError> {
        if profile.id == LOCAL_PROFILE_ID {
            return Err(AppError::InvalidInput(
                "Built-in local server cannot be modified".to_string(),
            ));
        }
        profile.is_local = false;
        let _guard = self.profiles_lock.lock().unwrap();
        let path = self.profiles_path();
        let mut profiles: Vec<ServerProfile> = read_json_list(&path)?;
        profiles.retain(|p| p.id != LOCAL_PROFILE_ID);
        if let Some(existing) = profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            profiles.push(profile);
        }
        write_json_atomic(&path, &profiles)?;
        Ok(with_local_profile(profiles))
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<Vec<ServerProfile>, AppError> {
        if profile_id == LOCAL_PROFILE_ID {
            return Err(AppError::InvalidInput(
                "Built-in local server cannot be deleted".to_string(),
            ));
        }
        let _guard = self.profiles_lock.lock().unwrap();
        let path = self.profiles_path();
        let mut profiles: Vec<ServerProfile> = read_json_list(&path)?;
        profiles.retain(|p| p.id != profile_id && p.id != LOCAL_PROFILE_ID);
        write_json_atomic(&path, &profiles)?;
        Ok(with_local_profile(profiles))
    }

    pub fn append_profiles(&self, new_profiles: Vec<ServerProfile>) -> Result<Vec<ServerProfile>, AppError> {
        let _guard = self.profiles_lock.lock().unwrap();
        let path = self.profiles_path();
        let mut profiles: Vec<ServerProfile> = read_json_list(&path)?;
        profiles.retain(|p| p.id != LOCAL_PROFILE_ID);
        let mut added = false;
        for mut profile in new_profiles {
            if profile.id == LOCAL_PROFILE_ID || profile.is_local {
                continue;
            }
            profile.is_local = false;
            profiles.push(profile);
            added = true;
        }
        if added {
            write_json_atomic(&path, &profiles)?;
        }
        Ok(with_local_profile(profiles))
    }

    pub fn list_known_hosts(&self) -> Result<Vec<KnownHostEntry>, AppError> {
        let _guard = self.known_hosts_lock.lock().unwrap();
        read_json_list(&self.known_hosts_path())
    }

    /// Every trusted fingerprint for a host, one per key algorithm.
    pub fn known_hosts_for(&self, host_port: &str) -> Result<Vec<KnownHostEntry>, AppError> {
        let _guard = self.known_hosts_lock.lock().unwrap();
        let entries: Vec<KnownHostEntry> = read_json_list(&self.known_hosts_path())?;
        Ok(entries
            .into_iter()
            .filter(|e| e.host_port == host_port)
            .collect())
    }

    pub fn upsert_known_host(&self, entry: KnownHostEntry) -> Result<(), AppError> {
        let _guard = self.known_hosts_lock.lock().unwrap();
        let path = self.known_hosts_path();
        let mut entries: Vec<KnownHostEntry> = read_json_list(&path)?;
        // One trusted fingerprint per host and key algorithm, like OpenSSH's known_hosts
        if let Some(existing) = entries
            .iter_mut()
            .find(|e| e.host_port == entry.host_port && e.key_type == entry.key_type)
        {
            *existing = entry;
        } else {
            entries.push(entry);
        }
        write_json_atomic(&path, &entries)
    }

    pub fn remove_known_host(&self, host_port: &str) -> Result<Vec<KnownHostEntry>, AppError> {
        let _guard = self.known_hosts_lock.lock().unwrap();
        let path = self.known_hosts_path();
        let mut entries: Vec<KnownHostEntry> = read_json_list(&path)?;
        entries.retain(|e| e.host_port != host_port);
        write_json_atomic(&path, &entries)?;
        Ok(entries)
    }

    /// Appends trusted host entries whose `(host_port, key_type)` does not
    /// already exist, leaving existing trusted keys untouched.
    pub fn append_known_hosts(&self, new_entries: Vec<KnownHostEntry>) -> Result<usize, AppError> {
        let _guard = self.known_hosts_lock.lock().unwrap();
        let path = self.known_hosts_path();
        let mut entries: Vec<KnownHostEntry> = read_json_list(&path)?;
        let mut added = 0usize;
        for entry in new_entries {
            if entries
                .iter()
                .any(|e| e.host_port == entry.host_port && e.key_type == entry.key_type)
            {
                continue;
            }
            entries.push(entry);
            added += 1;
        }
        if added > 0 {
            write_json_atomic(&path, &entries)?;
        }
        Ok(added)
    }

    // TODO(security): In debug builds (`tauri dev`), unsigned macOS binaries change CDHash
    // across rebuilds and cause OS Keychain prompts/ACL mismatches, so we store the AES-256-GCM
    // master key in an owner-only (0o600) `.vault.key` file inside app_data_dir. In signed
    // release builds, the master key is stored in the OS Keychain first with `.vault.key` as fallback.
    fn load_or_create_master_key(&self) -> Result<[u8; 32], AppError> {
        #[cfg(not(debug_assertions))]
        {
            if let Ok(Some(encoded)) = SecretStore::get_secret(VAULT_MASTER_KEY_ACCOUNT) {
                if let Ok(bytes) = BASE64.decode(encoded.trim()) {
                    if let Ok(arr) = <[u8; 32]>::try_from(bytes) {
                        return Ok(arr);
                    }
                }
            }
        }

        let key_path = self.vault_key_path();
        if key_path.exists() {
            let mut encoded = fs::read_to_string(&key_path)?;
            let decoded = BASE64.decode(encoded.trim()).map_err(|e| {
                AppError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
            })?;
            encoded.zeroize();
            if let Ok(arr) = <[u8; 32]>::try_from(decoded) {
                return Ok(arr);
            }
        }

        let key = Key::<Aes256Gcm>::generate();
        let mut arr = [0u8; 32];
        arr.copy_from_slice(key.as_slice());
        let mut encoded = BASE64.encode(arr);

        #[cfg(not(debug_assertions))]
        {
            if SecretStore::set_secret(VAULT_MASTER_KEY_ACCOUNT, &encoded).is_ok() {
                encoded.zeroize();
                return Ok(arr);
            }
        }

        write_bytes_atomic(&key_path, encoded.as_bytes())?;
        encoded.zeroize();
        Ok(arr)
    }

    pub fn set_secret(&self, profile_id: &str, secret: &str) -> Result<(), AppError> {
        let _guard = self.secrets_lock.lock().unwrap();
        let mut key_bytes = self.load_or_create_master_key()?;
        let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key_bytes));
        key_bytes.zeroize();

        let nonce = Nonce::generate();
        let ciphertext = cipher
            .encrypt(&nonce, secret.as_bytes())
            .map_err(|_| AppError::Keychain("Failed to encrypt secret".to_string()))?;

        let path = self.secrets_vault_path();
        let mut vault: HashMap<String, EncryptedSecret> = read_json_map(&path)?;
        vault.insert(
            profile_id.to_string(),
            EncryptedSecret {
                nonce_b64: BASE64.encode(nonce.as_slice()),
                ciphertext_b64: BASE64.encode(ciphertext),
            },
        );
        write_json_atomic(&path, &vault)
    }

    pub fn get_secret(&self, profile_id: &str) -> Result<Option<String>, AppError> {
        let _guard = self.secrets_lock.lock().unwrap();
        let path = self.secrets_vault_path();
        let vault: HashMap<String, EncryptedSecret> = read_json_map(&path)?;

        if let Some(entry) = vault.get(profile_id) {
            let mut key_bytes = self.load_or_create_master_key()?;
            let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key_bytes));
            key_bytes.zeroize();

            let nonce_bytes = BASE64.decode(entry.nonce_b64.trim()).map_err(|e| {
                AppError::Keychain(format!("Invalid vault nonce: {e}"))
            })?;
            let ciphertext = BASE64.decode(entry.ciphertext_b64.trim()).map_err(|e| {
                AppError::Keychain(format!("Invalid vault ciphertext: {e}"))
            })?;

            let nonce = Nonce::try_from(nonce_bytes.as_slice())
                .map_err(|_| AppError::Keychain("Invalid vault nonce length".to_string()))?;
            let plaintext = cipher
                .decrypt(&nonce, ciphertext.as_ref())
                .map_err(|_| AppError::Keychain("Failed to decrypt saved secret".to_string()))?;
            let secret = match String::from_utf8(plaintext) {
                Ok(s) => s,
                Err(e) => {
                    let mut raw = e.into_bytes();
                    raw.zeroize();
                    return Err(AppError::Keychain(
                        "Decrypted secret is not valid UTF-8".to_string(),
                    ));
                }
            };
            return Ok(Some(secret));
        }

        // Backward-compatible fallback to OS Keychain if user previously saved there
        Ok(SecretStore::get_secret(profile_id).ok().flatten())
    }

    pub fn set_ai_secret(&self, profile_id: &str, secret: &str) -> Result<(), AppError> {
        self.set_secret(&format!("ai:{profile_id}"), secret)
    }

    pub fn get_ai_secret(&self, profile_id: &str) -> Result<Option<String>, AppError> {
        self.get_secret(&format!("ai:{profile_id}"))
    }

    pub fn has_ai_secret(&self, profile_id: &str) -> bool {
        self.has_secret(&format!("ai:{profile_id}"))
    }

    pub fn delete_ai_secret(&self, profile_id: &str) -> Result<(), AppError> {
        self.delete_secret(&format!("ai:{profile_id}"))
    }

    pub fn delete_secret(&self, profile_id: &str) -> Result<(), AppError> {
        let _guard = self.secrets_lock.lock().unwrap();
        let path = self.secrets_vault_path();
        if path.exists() {
            let mut vault: HashMap<String, EncryptedSecret> = read_json_map(&path)?;
            if vault.remove(profile_id).is_some() {
                write_json_atomic(&path, &vault)?;
            }
        }
        let _ = SecretStore::delete_secret(profile_id);
        Ok(())
    }

    pub fn has_secret(&self, profile_id: &str) -> bool {
        let _guard = self.secrets_lock.lock().unwrap();
        if let Ok(vault) = read_json_map::<EncryptedSecret>(&self.secrets_vault_path()) {
            if vault.contains_key(profile_id) {
                return true;
            }
        }
        SecretStore::has_secret(profile_id)
    }

    pub fn has_saved_settings(&self) -> bool {
        self.settings_path().exists()
    }

    pub fn get_settings(&self) -> Result<AppSettings, AppError> {
        let _guard = self.settings_lock.lock().unwrap();
        read_settings(&self.settings_path()).map(AppSettings::sanitized)
    }

    pub fn save_settings(&self, settings: AppSettings) -> Result<AppSettings, AppError> {
        let sanitized = settings.sanitized();
        let _guard = self.settings_lock.lock().unwrap();
        write_json_atomic(&self.settings_path(), &sanitized)?;
        Ok(sanitized)
    }

    pub fn set_theme(&self, theme: &str) -> Result<AppSettings, AppError> {
        let normalized = match theme.trim() {
            "dark" => "dark",
            "light" => "light",
            "system" => "system",
            other => {
                return Err(AppError::InvalidInput(format!(
                    "Unsupported theme '{other}'"
                )))
            }
        };
        let _guard = self.settings_lock.lock().unwrap();
        let settings = AppSettings {
            theme: normalized.to_string(),
            ..read_settings(&self.settings_path())?
        };
        write_json_atomic(&self.settings_path(), &settings)?;
        Ok(settings)
    }

    /// How strictly AI commands must be confirmed; unknown values fall back.
    pub fn set_ai_permission(&self, permission: &str) -> Result<AppSettings, AppError> {
        let normalized = match permission.trim() {
            "confirm" => "confirm",
            "smart" => "smart",
            "auto" => "auto",
            other => {
                return Err(AppError::InvalidInput(format!(
                    "Unsupported AI permission level '{other}'"
                )))
            }
        };
        let _guard = self.settings_lock.lock().unwrap();
        let settings = AppSettings {
            ai_permission: normalized.to_string(),
            ..read_settings(&self.settings_path())?
        };
        write_json_atomic(&self.settings_path(), &settings)?;
        Ok(settings)
    }

    /// `None` follows the system language.
    pub fn set_locale(&self, locale: Option<&str>) -> Result<AppSettings, AppError> {
        let normalized = match locale.map(str::trim) {
            None | Some("") => None,
            Some("zh-CN") => Some("zh-CN"),
            Some("en-US") => Some("en-US"),
            Some(other) => {
                return Err(AppError::InvalidInput(format!(
                    "Unsupported locale '{other}'"
                )))
            }
        };
        let _guard = self.settings_lock.lock().unwrap();
        let settings = AppSettings {
            locale: normalized.map(ToString::to_string),
            ..read_settings(&self.settings_path())?
        };
        write_json_atomic(&self.settings_path(), &settings)?;
        Ok(settings)
    }

    pub fn set_terminal_settings(&self, terminal: TerminalSettings) -> Result<AppSettings, AppError> {
        let _guard = self.settings_lock.lock().unwrap();
        let settings = AppSettings {
            terminal: terminal.sanitized(),
            ..read_settings(&self.settings_path())?
        }
        .sanitized();
        write_json_atomic(&self.settings_path(), &settings)?;
        Ok(settings)
    }

    pub fn set_auto_check_updates(&self, enabled: bool) -> Result<AppSettings, AppError> {
        let _guard = self.settings_lock.lock().unwrap();
        let settings = AppSettings {
            auto_check_updates: enabled,
            ..read_settings(&self.settings_path())?
        }
        .sanitized();
        write_json_atomic(&self.settings_path(), &settings)?;
        Ok(settings)
    }

    pub fn list_custom_commands(&self) -> Result<Vec<CustomCommand>, AppError> {
        let _guard = self.commands_lock.lock().unwrap();
        read_json_list(&self.custom_commands_path())
    }

    pub fn upsert_custom_command(
        &self,
        mut command: CustomCommand,
    ) -> Result<Vec<CustomCommand>, AppError> {
        command.updated_at = now_rfc3339();
        let _guard = self.commands_lock.lock().unwrap();
        let path = self.custom_commands_path();
        let mut commands: Vec<CustomCommand> = read_json_list(&path)?;
        if let Some(existing) = commands.iter_mut().find(|item| item.id == command.id) {
            command.created_at = existing.created_at.clone();
            *existing = command;
        } else {
            if command.created_at.is_empty() {
                command.created_at = command.updated_at.clone();
            }
            commands.push(command);
        }
        write_json_atomic(&path, &commands)?;
        Ok(commands)
    }

    pub fn delete_custom_command(&self, command_id: &str) -> Result<Vec<CustomCommand>, AppError> {
        let _guard = self.commands_lock.lock().unwrap();
        let path = self.custom_commands_path();
        let mut commands: Vec<CustomCommand> = read_json_list(&path)?;
        commands.retain(|item| item.id != command_id);
        write_json_atomic(&path, &commands)?;
        Ok(commands)
    }

    pub fn append_custom_commands(
        &self,
        new_commands: Vec<CustomCommand>,
    ) -> Result<Vec<CustomCommand>, AppError> {
        let now = now_rfc3339();
        let _guard = self.commands_lock.lock().unwrap();
        let path = self.custom_commands_path();
        let mut commands: Vec<CustomCommand> = read_json_list(&path)?;
        let mut added = false;
        for mut cmd in new_commands {
            if cmd.created_at.is_empty() {
                cmd.created_at = now.clone();
            }
            cmd.updated_at = now.clone();
            commands.push(cmd);
            added = true;
        }
        if added {
            write_json_atomic(&path, &commands)?;
        }
        Ok(commands)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, AppError> {
        let _guard = self.projects_lock.lock().unwrap();
        read_json_list(&self.projects_path())
    }

    pub fn upsert_project(&self, mut project: Project) -> Result<Vec<Project>, AppError> {
        project.updated_at = now_rfc3339();
        let _guard = self.projects_lock.lock().unwrap();
        let path = self.projects_path();
        let mut projects: Vec<Project> = read_json_list(&path)?;
        if let Some(existing) = projects.iter_mut().find(|item| item.id == project.id) {
            project.created_at = existing.created_at.clone();
            *existing = project;
        } else {
            if project.created_at.is_empty() {
                project.created_at = project.updated_at.clone();
            }
            projects.push(project);
        }
        write_json_atomic(&path, &projects)?;
        Ok(projects)
    }

    /// Removing a project also removes the conversations that belong to it.
    pub fn delete_project(&self, project_id: &str) -> Result<Vec<Project>, AppError> {
        let mut projects: Vec<Project> = {
            let _guard = self.projects_lock.lock().unwrap();
            let path = self.projects_path();
            let mut projects: Vec<Project> = read_json_list(&path)?;
            projects.retain(|project| project.id != project_id);
            write_json_atomic(&path, &projects)?;
            projects
        };

        let _guard = self.chats_lock.lock().unwrap();
        let chat_path = self.chats_path();
        let mut chats: Vec<ChatSession> = read_json_list(&chat_path)?;
        let before = chats.len();
        chats.retain(|chat| chat.project_id != project_id);
        if chats.len() != before {
            write_json_atomic(&chat_path, &chats)?;
        }
        projects.shrink_to_fit();
        Ok(projects)
    }

    pub fn append_projects(&self, new_projects: Vec<Project>) -> Result<Vec<Project>, AppError> {
        let now = now_rfc3339();
        let _guard = self.projects_lock.lock().unwrap();
        let path = self.projects_path();
        let mut projects: Vec<Project> = read_json_list(&path)?;
        let mut added = false;
        for mut project in new_projects {
            if project.created_at.is_empty() {
                project.created_at = now.clone();
            }
            project.updated_at = now.clone();
            projects.push(project);
            added = true;
        }
        if added {
            write_json_atomic(&path, &projects)?;
        }
        Ok(projects)
    }

    pub fn list_chat_summaries(
        &self,
        project_id: &str,
    ) -> Result<Vec<ChatSessionSummary>, AppError> {
        let _guard = self.chats_lock.lock().unwrap();
        let chats: Vec<ChatSession> = read_json_list(&self.chats_path())?;
        let mut summaries: Vec<ChatSessionSummary> = chats
            .into_iter()
            .filter(|chat| chat.project_id == project_id)
            .map(|chat| ChatSessionSummary {
                id: chat.id,
                project_id: chat.project_id,
                title: chat.title,
                updated_at: chat.updated_at,
                message_count: chat.messages.len(),
            })
            .collect();
        summaries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        Ok(summaries)
    }

    pub fn get_chat_session(&self, chat_id: &str) -> Result<ChatSession, AppError> {
        let _guard = self.chats_lock.lock().unwrap();
        let chats: Vec<ChatSession> = read_json_list(&self.chats_path())?;
        chats
            .into_iter()
            .find(|chat| chat.id == chat_id)
            .ok_or_else(|| AppError::InvalidInput(format!("Chat session '{chat_id}' not found")))
    }

    pub fn upsert_chat_session(
        &self,
        mut session: ChatSession,
    ) -> Result<ChatSessionSummary, AppError> {
        if session.title.trim().is_empty() {
            session.title = "新对话".to_string();
        }
        if session.messages.len() > 5000 {
            return Err(AppError::InvalidInput(
                "Chat session is too long".to_string(),
            ));
        }
        session.updated_at = now_rfc3339();
        let _guard = self.chats_lock.lock().unwrap();
        let path = self.chats_path();
        let mut chats: Vec<ChatSession> = read_json_list(&path)?;
        let created_at = match chats.iter_mut().find(|chat| chat.id == session.id) {
            Some(existing) => {
                session.created_at = existing.created_at.clone();
                existing.created_at.clone()
            }
            None => {
                if session.created_at.is_empty() {
                    session.created_at = session.updated_at.clone();
                }
                session.created_at.clone()
            }
        };
        session.created_at = created_at;
        let summary = ChatSessionSummary {
            id: session.id.clone(),
            project_id: session.project_id.clone(),
            title: session.title.clone(),
            updated_at: session.updated_at.clone(),
            message_count: session.messages.len(),
        };
        match chats.iter_mut().find(|chat| chat.id == session.id) {
            Some(existing) => *existing = session,
            None => chats.push(session),
        }
        write_json_atomic(&path, &chats)?;
        Ok(summary)
    }

    pub fn delete_chat_session(&self, chat_id: &str) -> Result<(), AppError> {
        let _guard = self.chats_lock.lock().unwrap();
        let path = self.chats_path();
        let mut chats: Vec<ChatSession> = read_json_list(&path)?;
        let before = chats.len();
        chats.retain(|chat| chat.id != chat_id);
        if chats.len() != before {
            write_json_atomic(&path, &chats)?;
        }
        Ok(())
    }

    pub fn get_ai_settings(&self) -> Result<AiSettings, AppError> {
        let _guard = self.settings_lock.lock().unwrap();
        read_ai_settings(&self.ai_config_path()).map(AiSettings::sanitized)
    }

    pub fn save_ai_settings_full(&self, settings: AiSettings) -> Result<AiSettings, AppError> {
        let sanitized = settings.sanitized();
        let _guard = self.settings_lock.lock().unwrap();
        write_json_atomic(&self.ai_config_path(), &sanitized)?;
        Ok(sanitized)
    }

    pub fn has_saved_ai_config(&self) -> bool {
        self.ai_config_path().exists() || self.has_ai_api_key()
    }

    /// Stores the endpoint and model, updating both the provider entry and active state.
    /// The API key is handled separately so it never touches this plaintext file.
    #[cfg(test)]
    pub fn save_ai_settings(&self, base_url: &str, model: &str) -> Result<AiSettings, AppError> {
        let provider_id = infer_provider_id(base_url);
        self.upsert_ai_provider(provider_id, base_url, model, None, true)
    }

    pub fn upsert_ai_provider(
        &self,
        provider_id: &str,
        base_url: &str,
        model: &str,
        models: Option<Vec<String>>,
        activate: bool,
    ) -> Result<AiSettings, AppError> {
        let provider_id = validate_provider_id(provider_id)?;
        let base_url = base_url.trim().trim_end_matches('/');
        if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
            return Err(AppError::InvalidInput(
                "API base URL must start with http:// or https://".to_string(),
            ));
        }
        if base_url.len() > 2048 {
            return Err(AppError::InvalidInput(
                "API base URL is too long".to_string(),
            ));
        }
        let model = model.trim();
        if model.is_empty() {
            return Err(AppError::InvalidInput(
                "Model name cannot be empty".to_string(),
            ));
        }
        if model.len() > 256 {
            return Err(AppError::InvalidInput("Model name is too long".to_string()));
        }

        let clean_models = models.map(|list| sanitize_model_list(list));

        let _guard = self.settings_lock.lock().unwrap();
        let config_path = self.ai_config_path();
        let had_existing = config_path.exists() || self.has_ai_api_key();
        let mut settings = read_ai_settings(&config_path).map(AiSettings::sanitized)?;

        if settings.providers.is_empty() && had_existing {
            let legacy_id = settings
                .active_provider
                .clone()
                .unwrap_or_else(|| infer_provider_id(&settings.base_url).to_string());
            settings.providers.push(crate::models::AiProviderEntry {
                id: legacy_id,
                base_url: settings.base_url.clone(),
                model: settings.model.clone(),
                models: Vec::new(),
            });
        }

        if let Some(existing) = settings.providers.iter_mut().find(|p| p.id == provider_id) {
            existing.base_url = base_url.to_string();
            existing.model = model.to_string();
            if let Some(next_models) = clean_models {
                existing.models = next_models;
            }
        } else {
            settings.providers.push(crate::models::AiProviderEntry {
                id: provider_id.to_string(),
                base_url: base_url.to_string(),
                model: model.to_string(),
                models: clean_models.unwrap_or_default(),
            });
        }

        if activate || settings.active_provider.is_none() {
            settings.active_provider = Some(provider_id.to_string());
            settings.base_url = base_url.to_string();
            settings.model = model.to_string();
        }

        write_json_atomic(&config_path, &settings)?;
        Ok(settings)
    }

    pub fn save_ai_provider_models(
        &self,
        provider_id: &str,
        models: Vec<String>,
    ) -> Result<(), AppError> {
        let provider_id = validate_provider_id(provider_id)?;
        let clean_models = sanitize_model_list(models);
        let _guard = self.settings_lock.lock().unwrap();
        let config_path = self.ai_config_path();
        let mut settings = read_ai_settings(&config_path).map(AiSettings::sanitized)?;
        if let Some(existing) = settings.providers.iter_mut().find(|p| p.id == provider_id) {
            existing.models = clean_models;
            write_json_atomic(&config_path, &settings)?;
        }
        Ok(())
    }

    pub fn ai_api_key(&self) -> Result<Option<String>, AppError> {
        self.get_secret(AI_API_KEY_SECRET_ID)
    }

    pub fn has_ai_api_key(&self) -> bool {
        self.has_secret(AI_API_KEY_SECRET_ID)
    }

    #[cfg(test)]
    pub fn set_ai_api_key(&self, api_key: &str) -> Result<(), AppError> {
        self.set_secret(AI_API_KEY_SECRET_ID, api_key)
    }

    pub fn clear_ai_api_key(&self) -> Result<(), AppError> {
        self.delete_secret(AI_API_KEY_SECRET_ID)
    }

    pub fn ai_provider_api_key(
        &self,
        provider_id: &str,
        legacy_fallback: bool,
    ) -> Result<Option<String>, AppError> {
        let secret_id = ai_provider_secret_id(provider_id)?;
        if let Some(key) = self.get_secret(&secret_id)? {
            return Ok(Some(key));
        }
        if legacy_fallback {
            return self.ai_api_key();
        }
        Ok(None)
    }

    pub fn has_ai_provider_api_key(&self, provider_id: &str, legacy_fallback: bool) -> bool {
        let Ok(secret_id) = ai_provider_secret_id(provider_id) else {
            return false;
        };
        self.has_secret(&secret_id) || (legacy_fallback && self.has_ai_api_key())
    }

    pub fn set_ai_provider_api_key(&self, provider_id: &str, api_key: &str) -> Result<(), AppError> {
        let secret_id = ai_provider_secret_id(provider_id)?;
        self.set_secret(&secret_id, api_key)
    }

    pub fn clear_ai_provider_api_key(
        &self,
        provider_id: &str,
        clear_legacy: bool,
    ) -> Result<(), AppError> {
        let secret_id = ai_provider_secret_id(provider_id)?;
        self.delete_secret(&secret_id)?;
        if clear_legacy {
            self.clear_ai_api_key()?;
        }
        Ok(())
    }
}

pub fn infer_provider_id(base_url: &str) -> &'static str {
    let lower = base_url.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return "deepseek";
    }
    if lower.contains(":1234") {
        return "lmstudio";
    }
    if lower.contains(":11434") {
        return "ollama";
    }
    if lower.contains("deepseek") {
        return "deepseek";
    }
    if lower.contains("api.openai.com") {
        return "openai";
    }
    if lower.contains("generativelanguage.googleapis.com") {
        return "gemini";
    }
    if lower.contains("openrouter.ai") {
        return "openrouter";
    }
    if lower.contains("siliconflow") {
        return "siliconflow";
    }
    if lower.contains("dashscope.aliyuncs.com") {
        return "dashscope";
    }
    if lower.contains("volces.com") {
        return "volcengine";
    }
    if lower.contains("bigmodel.cn") {
        return "zhipu";
    }
    if lower.contains("moonshot.cn") {
        return "moonshot";
    }
    if lower.contains("minimax") {
        return "minimax";
    }
    if lower.contains("api.x.ai") {
        return "xai";
    }
    if lower.contains("api.groq.com") {
        return "groq";
    }
    if lower.contains("localhost") || lower.contains("127.0.0.1") {
        return "ollama";
    }
    "custom"
}

fn validate_provider_id(provider_id: &str) -> Result<&str, AppError> {
    let trimmed = provider_id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(AppError::InvalidInput("Invalid AI provider id".to_string()));
    }
    Ok(trimmed)
}

fn ai_provider_secret_id(provider_id: &str) -> Result<String, AppError> {
    let id = validate_provider_id(provider_id)?;
    Ok(format!("{AI_API_KEY_SECRET_ID}:{id}"))
}

fn sanitize_model_list(models: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in models {
        let trimmed = item.trim();
        if !trimmed.is_empty() && trimmed.len() <= 256 && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub(crate) fn now_rfc3339() -> String {
    use time::format_description::well_known::Rfc3339;
    time::OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| String::new())
}

/// Reads `ai_config.json`, treating a missing or empty file as defaults.
fn read_ai_settings(path: &Path) -> Result<AiSettings, AppError> {
    if !path.exists() {
        return Ok(AiSettings::default());
    }
    let content = fs::read_to_string(path)?;
    if content.trim().is_empty() {
        return Ok(AiSettings::default());
    }
    serde_json::from_str(&content)
        .map_err(|e| AppError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

/// Reads `settings.json`, treating a missing or empty file as defaults.
fn read_settings(path: &Path) -> Result<AppSettings, AppError> {
    if !path.exists() {
        return Ok(AppSettings::default());
    }
    let content = fs::read_to_string(path)?;
    if content.trim().is_empty() {
        return Ok(AppSettings::default());
    }
    serde_json::from_str(&content)
        .map_err(|e| AppError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

fn read_json_list<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Vec<T>, AppError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(path)?;
    if content.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&content)
        .map_err(|e| AppError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

fn read_json_map<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> Result<HashMap<String, T>, AppError> {
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let content = fs::read_to_string(path)?;
    if content.trim().is_empty() {
        return Ok(HashMap::new());
    }
    serde_json::from_str(&content)
        .map_err(|e| AppError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

fn write_json_atomic<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), AppError> {
    let serialized = serde_json::to_vec_pretty(value)
        .map_err(|e| AppError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
    write_bytes_atomic(path, &serialized)
}

pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp_path = path.with_extension(format!("tmp.{}", Uuid::new_v4()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(&tmp_path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);

    fs::rename(&tmp_path, path)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }

    Ok(())
}

pub struct SecretStore;

impl SecretStore {
    #[cfg_attr(debug_assertions, allow(dead_code))]
    pub fn set_secret(profile_id: &str, secret: &str) -> Result<(), AppError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, profile_id)
            .map_err(|e| AppError::Keychain(e.to_string()))?;
        entry
            .set_password(secret)
            .map_err(|e| AppError::Keychain(e.to_string()))
    }

    pub fn get_secret(profile_id: &str) -> Result<Option<String>, AppError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, profile_id)
            .map_err(|e| AppError::Keychain(e.to_string()))?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => {
                let legacy = keyring::Entry::new(LEGACY_KEYRING_SERVICE, profile_id)
                    .map_err(|e| AppError::Keychain(e.to_string()))?;
                match legacy.get_password() {
                    Ok(secret) => {
                        let _ = entry.set_password(&secret);
                        Ok(Some(secret))
                    }
                    Err(keyring::Error::NoEntry) => Ok(None),
                    Err(e) => Err(AppError::Keychain(e.to_string())),
                }
            }
            Err(e) => Err(AppError::Keychain(e.to_string())),
        }
    }

    pub fn delete_secret(profile_id: &str) -> Result<(), AppError> {
        if let Ok(legacy) = keyring::Entry::new(LEGACY_KEYRING_SERVICE, profile_id) {
            let _ = legacy.delete_credential();
        }
        let entry = keyring::Entry::new(KEYRING_SERVICE, profile_id)
            .map_err(|e| AppError::Keychain(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::Keychain(e.to_string())),
        }
    }

    pub fn has_secret(profile_id: &str) -> bool {
        matches!(Self::get_secret(profile_id), Ok(Some(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AuthType;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flint-ssh-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn profiles_do_not_persist_secrets() {
        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();

        let profile = ServerProfile {
            id: "prof-1".into(),
            name: "Prod".into(),
            host: "10.0.0.1".into(),
            port: 22,
            username: "deploy".into(),
            auth_type: AuthType::Password,
            private_key_path: None,
            save_secret: true,
            ai_share_account: false,
            ai_username: "ai-operator".into(),
            port_forwards: vec![crate::models::PortForwardConfig {
                id: "fwd-1".into(),
                kind: crate::models::ForwardKind::Local,
                bind_host: "127.0.0.1".into(),
                bind_port: 8080,
                target_host: Some("127.0.0.1".into()),
                target_port: Some(80),
            }],
            is_local: false,
        };

        let saved = storage.upsert_profile(profile.clone()).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].id, LOCAL_PROFILE_ID);
        assert!(saved[0].is_local);
        assert_eq!(saved[1], profile);

        let raw = fs::read_to_string(dir.join("profiles.json")).unwrap();
        assert!(!raw.contains(LOCAL_PROFILE_ID));
        // AuthType serializes as `"authType": "password"`, so verify no secret field/value exists
        assert!(!raw.contains("\"password\":"));
        assert!(!raw.contains("\"passphrase\":"));
        assert!(!raw.contains("\"secret\":"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join("profiles.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let after_del = storage.delete_profile("prof-1").unwrap();
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].id, LOCAL_PROFILE_ID);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn local_profile_is_always_present_and_protected() {
        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();

        let initial = storage.list_profiles().unwrap();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].id, LOCAL_PROFILE_ID);
        assert!(initial[0].is_local);

        assert!(storage.upsert_profile(initial[0].clone()).is_err());
        assert!(storage.delete_profile(LOCAL_PROFILE_ID).is_err());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn known_hosts_are_tracked_per_key_algorithm() {
        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();

        let ed25519 = KnownHostEntry {
            host_port: "example.com:22".into(),
            key_type: "ssh-ed25519".into(),
            fingerprint: "SHA256:abc123".into(),
            trusted_at: "2026-12-03T12:00:00Z".into(),
        };
        storage.upsert_known_host(ed25519.clone()).unwrap();
        assert_eq!(
            storage.known_hosts_for("example.com:22").unwrap(),
            vec![ed25519.clone()]
        );

        // A second algorithm for the same host coexists instead of replacing the first one
        let rsa = KnownHostEntry {
            host_port: "example.com:22".into(),
            key_type: "rsa-sha2-512".into(),
            fingerprint: "SHA256:rsa".into(),
            trusted_at: "2026-12-03T12:01:00Z".into(),
        };
        storage.upsert_known_host(rsa.clone()).unwrap();
        let mut known = storage.known_hosts_for("example.com:22").unwrap();
        known.sort_by(|a, b| a.key_type.cmp(&b.key_type));
        assert_eq!(known, vec![rsa.clone(), ed25519.clone()]);

        // Re-trusting one algorithm replaces only that entry
        let rotated = KnownHostEntry {
            fingerprint: "SHA256:xyz789".into(),
            trusted_at: "2026-12-03T12:05:00Z".into(),
            ..ed25519.clone()
        };
        storage.upsert_known_host(rotated.clone()).unwrap();
        let known = storage.known_hosts_for("example.com:22").unwrap();
        assert_eq!(known.len(), 2);
        assert!(known.contains(&rsa));
        assert!(known.contains(&rotated));
        assert!(!known.contains(&ed25519));

        // Removing the host drops every algorithm at once
        let left = storage.remove_known_host("example.com:22").unwrap();
        assert!(left.is_empty());
        assert!(storage
            .known_hosts_for("example.com:22")
            .unwrap()
            .is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn vault_encrypts_and_roundtrips_secrets() {
        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();

        let secret = "super-secret-ssh-password-!@#123";
        storage.set_secret("prof-vault-1", secret).unwrap();

        assert!(storage.has_secret("prof-vault-1"));
        assert_eq!(
            storage.get_secret("prof-vault-1").unwrap().as_deref(),
            Some(secret)
        );

        let raw_vault = fs::read_to_string(dir.join("secrets.vault.json")).unwrap();
        assert!(!raw_vault.contains(secret));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let vault_mode = fs::metadata(dir.join("secrets.vault.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(vault_mode, 0o600);
        }

        storage.delete_secret("prof-vault-1").unwrap();
        assert!(!storage.has_secret("prof-vault-1"));
        assert_eq!(storage.get_secret("prof-vault-1").unwrap(), None);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_roundtrip_without_resetting_each_other() {
        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();

        let defaults = storage.get_settings().unwrap();
        assert_eq!(defaults.theme, "dark");
        assert_eq!(defaults.locale, None);

        // Changing either setting must not reset the other
        assert_eq!(storage.set_theme("light").unwrap().theme, "light");
        assert_eq!(
            storage.set_locale(Some("en-US")).unwrap().locale,
            Some("en-US".to_string())
        );
        assert_eq!(storage.get_settings().unwrap().theme, "light");
        assert_eq!(
            storage.set_theme("dark").unwrap().locale,
            Some("en-US".to_string())
        );
        assert_eq!(
            storage.set_locale(Some("zh-CN")).unwrap().theme,
            "dark"
        );

        // Back to following the system language
        assert_eq!(storage.set_locale(None).unwrap().locale, None);
        assert_eq!(storage.get_settings().unwrap().locale, None);

        // The AI permission level survives unrelated settings changes
        assert_eq!(storage.get_settings().unwrap().ai_permission, "confirm");
        assert_eq!(storage.set_ai_permission("smart").unwrap().ai_permission, "smart");
        assert_eq!(storage.set_theme("light").unwrap().ai_permission, "smart");
        assert_eq!(storage.set_locale(Some("zh-CN")).unwrap().ai_permission, "smart");
        assert_eq!(storage.set_ai_permission("auto").unwrap().theme, "light");
        assert!(storage.set_ai_permission("invalid").is_err());

        assert!(storage.set_theme("invalid").is_err());
        assert!(storage.set_locale(Some("fr-FR")).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn projects_and_chat_sessions_roundtrip() {
        use serde_json::json;

        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();

        let project = Project {
            id: "proj-1".into(),
            name: "电商生产环境".into(),
            server_ids: vec!["srv-1".into(), "srv-2".into()],
            created_at: String::new(),
            updated_at: String::new(),
        };
        let saved = storage.upsert_project(project).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "电商生产环境");
        assert_eq!(saved[0].server_ids.len(), 2);
        assert!(!saved[0].created_at.is_empty());
        let created_at = saved[0].created_at.clone();

        // Editing keeps the original creation time
        let edited = storage
            .upsert_project(Project {
                name: "电商生产环境 v2".into(),
                server_ids: vec!["srv-1".into()],
                ..saved[0].clone()
            })
            .unwrap();
        assert_eq!(edited[0].name, "电商生产环境 v2");
        assert_eq!(edited[0].created_at, created_at);
        assert_eq!(edited[0].server_ids, vec!["srv-1".to_string()]);

        let chat = ChatSession {
            id: "chat-1".into(),
            project_id: "proj-1".into(),
            title: "磁盘排查".into(),
            messages: vec![json!({"role": "user", "content": "看看磁盘"})],
            created_at: String::new(),
            updated_at: String::new(),
        };
        let summary = storage.upsert_chat_session(chat).unwrap();
        assert_eq!(summary.message_count, 1);
        assert_eq!(summary.title, "磁盘排查");

        let loaded = storage.get_chat_session("chat-1").unwrap();
        assert_eq!(loaded.messages.len(), 1);
        assert_eq!(loaded.messages[0]["content"], "看看磁盘");

        let summaries = storage.list_chat_summaries("proj-1").unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].id, "chat-1");

        // A second chat sorts ahead of the older one
        storage
            .upsert_chat_session(ChatSession {
                id: "chat-2".into(),
                project_id: "proj-1".into(),
                title: "第二段对话".into(),
                messages: vec![json!({"role": "user", "content": "你好"})],
                created_at: String::new(),
                updated_at: String::new(),
            })
            .unwrap();
        let summaries = storage.list_chat_summaries("proj-1").unwrap();
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].id, "chat-2");

        // Deleting the project removes its conversations too
        let left = storage.delete_project("proj-1").unwrap();
        assert!(left.is_empty());
        assert!(storage.list_chat_summaries("proj-1").unwrap().is_empty());
        assert!(storage.get_chat_session("chat-1").is_err());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn custom_commands_roundtrip() {
        use crate::models::CommandScope;

        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();

        let command = CustomCommand {
            id: "cmd-1".into(),
            alias: "nginx-error".into(),
            command: "tail -f /www/server/nginx/logs/error.log".into(),
            scope: CommandScope::Global,
            server_ids: vec![],
            created_at: String::new(),
            updated_at: String::new(),
        };
        let saved = storage.upsert_custom_command(command).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].alias, "nginx-error");
        assert!(!saved[0].created_at.is_empty());
        let created_at = saved[0].created_at.clone();

        // Editing keeps the original creation timestamp
        let edited = storage
            .upsert_custom_command(CustomCommand {
                alias: "nginx-502".into(),
                command: "grep \"502\" /www/wwwlogs/yourdomain.com.error.log".into(),
                ..saved[0].clone()
            })
            .unwrap();
        assert_eq!(edited[0].alias, "nginx-502");
        assert_eq!(edited[0].created_at, created_at);

        assert_eq!(storage.list_custom_commands().unwrap().len(), 1);
        let left = storage.delete_custom_command("cmd-1").unwrap();
        assert!(left.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ai_secrets_are_stored_separately_from_login_secrets() {
        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();
        storage.set_secret("prof-1", "login-pw").unwrap();
        storage.set_ai_secret("prof-1", "ai-pw").unwrap();

        assert_eq!(storage.get_secret("prof-1").unwrap().as_deref(), Some("login-pw"));
        assert_eq!(storage.get_ai_secret("prof-1").unwrap().as_deref(), Some("ai-pw"));
        assert!(storage.has_ai_secret("prof-1"));

        storage.delete_ai_secret("prof-1").unwrap();
        assert!(!storage.has_ai_secret("prof-1"));
        assert_eq!(storage.get_secret("prof-1").unwrap().as_deref(), Some("login-pw"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_written_before_the_locale_existed_still_load() {
        let dir = temp_dir();
        // Older versions persisted a theme only; the missing locale means "follow the system"
        fs::write(dir.join("settings.json"), r#"{"theme":"light"}"#).unwrap();
        let storage = Storage::new(dir.clone()).unwrap();

        let settings = storage.get_settings().unwrap();
        assert_eq!(settings.theme, "light");
        assert_eq!(settings.locale, None);
        assert_eq!(settings.ai_permission, "confirm");
        assert_eq!(settings.terminal, TerminalSettings::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn terminal_settings_roundtrip_and_sanitize() {
        let dir = temp_dir();
        let storage = Storage::new(dir.clone()).unwrap();

        storage.set_theme("light").unwrap();
        storage.set_locale(Some("en-US")).unwrap();

        let saved = storage
            .set_terminal_settings(TerminalSettings {
                font_family: "fira_code".into(),
                font_size: 99,
                cursor_style: "underline".into(),
                cursor_blink: false,
                color_scheme: "native".into(),
                command_completion: false,
                local_independent: false,
                local_mode: "native".into(),
                local_color_scheme: "invalid_scheme".into(),
                local_command_completion: true,
            })
            .unwrap();

        assert_eq!(saved.theme, "light");
        assert_eq!(saved.locale.as_deref(), Some("en-US"));
        assert_eq!(saved.terminal.font_family, "fira_code");
        assert_eq!(saved.terminal.font_size, 22);
        assert_eq!(saved.terminal.cursor_style, "underline");
        assert!(!saved.terminal.cursor_blink);
        assert_eq!(saved.terminal.color_scheme, "native");
        assert!(!saved.terminal.command_completion);
        assert_eq!(saved.terminal.local_mode, "native");
        assert!(!saved.terminal.local_independent);
        assert_eq!(saved.terminal.local_color_scheme, "follow");
        assert!(saved.terminal.local_command_completion);

        let reloaded = storage.get_settings().unwrap();
        assert_eq!(reloaded.terminal, saved.terminal);
        let _ = fs::remove_dir_all(dir);
    }
}
