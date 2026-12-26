use std::path::PathBuf;
use std::sync::Arc;

use uuid::Uuid;

use crate::ai::AiService;
use crate::backup;
use crate::completion::RecentCommandStore;
use crate::error::AppError;
use crate::events::EventSink;
use crate::models::{
    AiChatRequest, AiChatResult, AiConfig, AiEvent, AppSettings, BackupExportRequest,
    BackupExportResult, BackupImportRequest, BackupImportResult, BackupPreview, ChatSession,
    ChatSessionSummary, CommandScope, ConnectRequest, CustomCommand, ExecOutputEvent, ExecResult,
    ForwardKind, KnownHostEntry, PortForwardConfig, PortForwardInfo, Project, SaveAiConfigRequest,
    SaveCustomCommandRequest, SaveProfileRequest, SaveProjectRequest, ServerProfile, SessionInfo,
    SshConfigHosts, StartForwardRequest, TerminalEvent, TerminalSettings, TransferProgress,
    LOCAL_PROFILE_ID,
};
use crate::ssh::config::read_ssh_config;
use crate::ssh::manager::SessionManager;
use crate::ssh::sftp::SftpDirListing;
use crate::storage::Storage;

pub struct AppBackend {
    pub data_dir: PathBuf,
    pub storage: Arc<Storage>,
    pub sessions: Arc<SessionManager>,
    pub ai: Arc<AiService>,
    pub recent_commands: Arc<RecentCommandStore>,
}

/// Resolves the persistent FlintSSH data directory (`<app_data_dir>/com.flintssh.app`),
/// migrating existing configuration & encrypted vault files from legacy `com.fluxssh.app`
/// automatically on first launch so saved servers, projects, chats, and secrets carry over.
pub fn default_app_data_dir() -> PathBuf {
    let (target, legacy) = if let Some(dir) = dirs::data_dir() {
        (dir.join("com.flintssh.app"), dir.join("com.fluxssh.app"))
    } else if let Some(home) = dirs::home_dir() {
        (home.join(".flintssh"), home.join(".fluxssh"))
    } else {
        (PathBuf::from(".flintssh"), PathBuf::from(".fluxssh"))
    };

    if !target.exists() && legacy.is_dir() {
        let _ = copy_dir_recursive(&legacy, &target);
    }
    target
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if file_type.is_file() && !dst_path.exists() {
            std::fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

impl AppBackend {
    pub fn open_default() -> Result<Self, AppError> {
        Self::open_in_dir(default_app_data_dir())
    }

    pub fn open_in_dir(data_dir: PathBuf) -> Result<Self, AppError> {
        let storage = Arc::new(Storage::new(data_dir.clone())?);
        let sessions = Arc::new(SessionManager::new());
        let ai = Arc::new(AiService::new());
        let recent_commands = Arc::new(RecentCommandStore::load(&data_dir));
        Ok(Self {
            data_dir,
            storage,
            sessions,
            ai,
            recent_commands,
        })
    }

    pub fn list_profiles(&self) -> Result<Vec<ServerProfile>, AppError> {
        self.storage.list_profiles()
    }

    pub fn save_profile(&self, mut req: SaveProfileRequest) -> Result<Vec<ServerProfile>, AppError> {
        if req.name.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "Profile name cannot be empty".to_string(),
            ));
        }
        if req.host.trim().is_empty() {
            return Err(AppError::InvalidInput("Host cannot be empty".to_string()));
        }
        if req.username.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "Username cannot be empty".to_string(),
            ));
        }

        let id = req
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        if id == LOCAL_PROFILE_ID {
            return Err(AppError::InvalidInput(
                "Built-in local server cannot be modified".to_string(),
            ));
        }

        let ai_username = req.ai_username.trim().to_string();
        if !req.ai_share_account && ai_username.is_empty() {
            return Err(AppError::InvalidInput(
                "AI username cannot be empty when a dedicated AI account is used".to_string(),
            ));
        }
        if !req.ai_share_account
            && req
                .ai_secret
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .is_none()
            && !self.storage.has_ai_secret(&id)
        {
            return Err(AppError::InvalidInput(
                "AI password is required when a dedicated AI account is used".to_string(),
            ));
        }

        let port_forwards = normalize_port_forwards(std::mem::take(&mut req.port_forwards))?;

        let profile = ServerProfile {
            id: id.clone(),
            name: req.name.trim().to_string(),
            host: req.host.trim().to_string(),
            port: req.port,
            username: req.username.trim().to_string(),
            auth_type: req.auth_type,
            private_key_path: req
                .private_key_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            save_secret: req.save_secret,
            ai_share_account: req.ai_share_account,
            ai_username,
            port_forwards,
            is_local: false,
        };

        if !req.save_secret || req.clear_secret {
            self.storage.delete_secret(&id)?;
        } else if let Some(secret) = req.secret.as_deref().filter(|s| !s.is_empty()) {
            self.storage.set_secret(&id, secret)?;
        }

        if req.clear_ai_secret {
            self.storage.delete_ai_secret(&id)?;
        } else if let Some(secret) = req.ai_secret.as_deref().filter(|s| !s.is_empty()) {
            self.storage.set_ai_secret(&id, secret)?;
        }

        self.storage.upsert_profile(profile)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<Vec<ServerProfile>, AppError> {
        if profile_id == LOCAL_PROFILE_ID {
            return Err(AppError::InvalidInput(
                "Built-in local server cannot be deleted".to_string(),
            ));
        }
        let _ = self.storage.delete_secret(profile_id);
        let _ = self.storage.delete_ai_secret(profile_id);
        self.storage.delete_profile(profile_id)
    }

    pub fn list_ssh_config_hosts(&self) -> SshConfigHosts {
        read_ssh_config()
    }

    pub fn has_saved_secret(&self, profile_id: &str) -> bool {
        self.storage.has_secret(profile_id)
    }

    pub fn has_saved_ai_secret(&self, profile_id: &str) -> bool {
        self.storage.has_ai_secret(profile_id)
    }

    pub fn list_known_hosts(&self) -> Result<Vec<KnownHostEntry>, AppError> {
        self.storage.list_known_hosts()
    }

    pub fn remove_known_host(&self, host_port: &str) -> Result<Vec<KnownHostEntry>, AppError> {
        self.storage.remove_known_host(host_port)
    }

    pub async fn ssh_connect(
        &self,
        req: ConnectRequest,
        on_event: EventSink<TerminalEvent>,
    ) -> Result<SessionInfo, AppError> {
        self.sessions
            .connect(self.storage.clone(), req, on_event)
            .await
    }

    pub async fn ssh_open_terminal(
        &self,
        session_id: &str,
        cols: u32,
        rows: u32,
        on_event: EventSink<TerminalEvent>,
    ) -> Result<String, AppError> {
        self.sessions
            .open_terminal(session_id, cols, rows, on_event)
            .await
    }

    pub async fn ssh_close_terminal(
        &self,
        session_id: &str,
        terminal_id: &str,
    ) -> Result<(), AppError> {
        self.sessions.close_terminal(session_id, terminal_id).await
    }

    pub async fn ssh_write(
        &self,
        session_id: &str,
        terminal_id: &str,
        data: Vec<u8>,
    ) -> Result<(), AppError> {
        self.sessions.send_input(session_id, terminal_id, data).await
    }

    pub async fn ssh_resize(
        &self,
        session_id: &str,
        terminal_id: &str,
        cols: u32,
        rows: u32,
    ) -> Result<(), AppError> {
        self.sessions.resize(session_id, terminal_id, cols, rows).await
    }

    pub async fn ssh_disconnect(&self, session_id: &str) -> Result<(), AppError> {
        self.sessions.disconnect(session_id).await
    }

    pub async fn sftp_list_dir(
        &self,
        session_id: &str,
        path: &str,
    ) -> Result<SftpDirListing, AppError> {
        self.sessions.sftp_list_dir(session_id, path).await
    }

    pub async fn sftp_mkdir(
        &self,
        session_id: &str,
        parent_dir: &str,
        folder_name: &str,
    ) -> Result<String, AppError> {
        self.sessions
            .sftp_mkdir(session_id, parent_dir, folder_name)
            .await
    }

    pub async fn sftp_rename(
        &self,
        session_id: &str,
        old_path: &str,
        new_name: &str,
    ) -> Result<String, AppError> {
        self.sessions
            .sftp_rename(session_id, old_path, new_name)
            .await
    }

    pub async fn sftp_delete(
        &self,
        session_id: &str,
        path: &str,
        is_dir: bool,
    ) -> Result<(), AppError> {
        self.sessions.sftp_delete(session_id, path, is_dir).await
    }

    pub async fn sftp_create_file(
        &self,
        session_id: &str,
        parent_dir: &str,
        file_name: &str,
    ) -> Result<String, AppError> {
        self.sessions
            .sftp_create_file(session_id, parent_dir, file_name)
            .await
    }

    pub async fn sftp_read_file(
        &self,
        session_id: &str,
        path: &str,
    ) -> Result<crate::models::FileContent, AppError> {
        self.sessions.sftp_read_file(session_id, path).await
    }

    pub async fn sftp_write_file(
        &self,
        session_id: &str,
        path: &str,
        data: &[u8],
    ) -> Result<(), AppError> {
        self.sessions.sftp_write_file(session_id, path, data).await
    }

    pub async fn sftp_upload(
        &self,
        session_id: &str,
        transfer_id: String,
        local_path: &str,
        remote_dir: &str,
        overwrite: bool,
        on_progress: EventSink<TransferProgress>,
    ) -> Result<(), AppError> {
        self.sessions
            .sftp_upload(
                session_id,
                transfer_id,
                local_path,
                remote_dir,
                overwrite,
                on_progress,
            )
            .await
    }

    pub async fn sftp_download(
        &self,
        session_id: &str,
        transfer_id: String,
        remote_path: &str,
        local_path: &str,
        on_progress: EventSink<TransferProgress>,
    ) -> Result<(), AppError> {
        self.sessions
            .sftp_download(
                session_id,
                transfer_id,
                remote_path,
                local_path,
                on_progress,
            )
            .await
    }

    pub async fn sftp_cancel_transfer(&self, transfer_id: &str) -> Result<(), AppError> {
        self.sessions.cancel_transfer(transfer_id).await
    }

    pub fn get_settings(&self) -> Result<AppSettings, AppError> {
        self.storage.get_settings()
    }

    pub fn set_theme(&self, theme: &str) -> Result<AppSettings, AppError> {
        self.storage.set_theme(theme)
    }

    pub fn set_ai_permission(&self, permission: &str) -> Result<AppSettings, AppError> {
        self.storage.set_ai_permission(permission)
    }

    pub fn set_locale(&self, locale: Option<&str>) -> Result<AppSettings, AppError> {
        self.storage.set_locale(locale)
    }

    pub fn set_terminal_settings(
        &self,
        terminal: TerminalSettings,
    ) -> Result<AppSettings, AppError> {
        self.storage.set_terminal_settings(terminal)
    }

    pub fn set_auto_check_updates(&self, enabled: bool) -> Result<AppSettings, AppError> {
        self.storage.set_auto_check_updates(enabled)
    }

    pub fn ai_get_config(&self) -> Result<AiConfig, AppError> {
        self.ai.config(&self.storage)
    }

    pub fn ai_save_config(&self, req: SaveAiConfigRequest) -> Result<AiConfig, AppError> {
        self.ai.save_config(&self.storage, req)
    }

    pub async fn ai_list_models(&self, provider_id: Option<String>) -> Result<Vec<String>, AppError> {
        self.ai.list_models(self.storage.clone(), provider_id).await
    }

    pub async fn ai_chat(
        &self,
        req: AiChatRequest,
        on_event: EventSink<AiEvent>,
    ) -> Result<AiChatResult, AppError> {
        self.ai
            .chat(self.storage.clone(), req, &|event| {
                let _ = on_event.send(event);
            })
            .await
    }

    pub async fn ai_exec(
        &self,
        session_id: &str,
        command: &str,
        on_output: Option<EventSink<ExecOutputEvent>>,
    ) -> Result<ExecResult, AppError> {
        self.sessions
            .exec_command(session_id, command, on_output)
            .await
    }

    pub async fn ai_cancel(&self, request_id: &str) {
        self.ai.cancel(request_id).await;
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, AppError> {
        self.storage.list_projects()
    }

    pub fn save_project(&self, req: SaveProjectRequest) -> Result<Vec<Project>, AppError> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput(
                "Project name cannot be empty".to_string(),
            ));
        }
        if name.chars().count() > 80 {
            return Err(AppError::InvalidInput(
                "Project name is too long".to_string(),
            ));
        }
        let mut server_ids: Vec<String> = Vec::new();
        for id in req.server_ids {
            let id = id.trim();
            if !id.is_empty() && !server_ids.iter().any(|existing| existing == id) {
                server_ids.push(id.to_string());
            }
        }
        let id = req
            .id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        self.storage.upsert_project(Project {
            id,
            name: name.to_string(),
            server_ids,
            created_at: String::new(),
            updated_at: String::new(),
        })
    }

    pub fn delete_project(&self, project_id: &str) -> Result<Vec<Project>, AppError> {
        self.storage.delete_project(project_id)
    }

    pub fn list_chat_sessions(&self, project_id: &str) -> Result<Vec<ChatSessionSummary>, AppError> {
        self.storage.list_chat_summaries(project_id)
    }

    pub fn get_chat_session(&self, chat_id: &str) -> Result<ChatSession, AppError> {
        self.storage.get_chat_session(chat_id)
    }

    pub fn save_chat_session(&self, session: ChatSession) -> Result<ChatSessionSummary, AppError> {
        if session.project_id.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "Chat session must belong to a project".to_string(),
            ));
        }
        self.storage.upsert_chat_session(session)
    }

    pub fn delete_chat_session(&self, chat_id: &str) -> Result<(), AppError> {
        self.storage.delete_chat_session(chat_id)
    }

    pub fn list_custom_commands(&self) -> Result<Vec<CustomCommand>, AppError> {
        self.storage.list_custom_commands()
    }

    pub fn save_custom_command(
        &self,
        req: SaveCustomCommandRequest,
    ) -> Result<Vec<CustomCommand>, AppError> {
        let command = req.command.trim();
        if command.is_empty() {
            return Err(AppError::InvalidInput(
                "Command cannot be empty".to_string(),
            ));
        }
        if command.contains('\n') || command.contains('\r') || command.contains('\0') {
            return Err(AppError::InvalidInput(
                "Command must be a single line".to_string(),
            ));
        }
        if command.chars().count() > 4000 {
            return Err(AppError::InvalidInput("Command is too long".to_string()));
        }

        let alias = req.alias.unwrap_or_default().trim().to_string();
        if alias.contains('\n') || alias.contains('\r') || alias.contains('\0') {
            return Err(AppError::InvalidInput(
                "Alias must be a single line".to_string(),
            ));
        }
        if alias.chars().count() > 80 {
            return Err(AppError::InvalidInput("Alias is too long".to_string()));
        }

        let mut server_ids: Vec<String> = Vec::new();
        for id in req.server_ids {
            let id = id.trim();
            if !id.is_empty() && !server_ids.iter().any(|existing| existing == id) {
                server_ids.push(id.to_string());
            }
        }
        let scope = match req.scope {
            CommandScope::Global => {
                server_ids.clear();
                CommandScope::Global
            }
            CommandScope::Server => {
                if server_ids.is_empty() {
                    return Err(AppError::InvalidInput(
                        "Select at least one server".to_string(),
                    ));
                }
                CommandScope::Server
            }
        };

        let id = req
            .id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        self.storage.upsert_custom_command(CustomCommand {
            id,
            alias,
            command: command.to_string(),
            scope,
            server_ids,
            created_at: String::new(),
            updated_at: String::new(),
        })
    }

    pub fn delete_custom_command(&self, command_id: &str) -> Result<Vec<CustomCommand>, AppError> {
        self.storage.delete_custom_command(command_id)
    }

    pub async fn start_port_forward(
        &self,
        req: StartForwardRequest,
    ) -> Result<PortForwardInfo, AppError> {
        self.sessions.start_port_forward(req).await
    }

    pub async fn stop_port_forward(&self, forward_id: &str) -> Result<(), AppError> {
        self.sessions.stop_port_forward(forward_id).await
    }

    pub async fn list_port_forwards(&self, session_id: &str) -> Vec<PortForwardInfo> {
        self.sessions.list_port_forwards(session_id).await
    }

    pub async fn export_backup(
        &self,
        req: BackupExportRequest,
    ) -> Result<BackupExportResult, AppError> {
        let storage = self.storage.clone();
        tokio::task::spawn_blocking(move || backup::export_backup(&storage, &req))
            .await
            .map_err(|err| AppError::Io(std::io::Error::other(err.to_string())))?
    }

    pub async fn inspect_backup(&self, file_path: String) -> Result<BackupPreview, AppError> {
        tokio::task::spawn_blocking(move || backup::inspect_backup(&file_path))
            .await
            .map_err(|err| AppError::Io(std::io::Error::other(err.to_string())))?
    }

    pub async fn import_backup(
        &self,
        req: BackupImportRequest,
    ) -> Result<BackupImportResult, AppError> {
        let storage = self.storage.clone();
        tokio::task::spawn_blocking(move || backup::import_backup(&storage, &req))
            .await
            .map_err(|err| AppError::Io(std::io::Error::other(err.to_string())))?
    }
}

pub fn normalize_port_forwards(
    rules: Vec<PortForwardConfig>,
) -> Result<Vec<PortForwardConfig>, AppError> {
    if rules.len() > 50 {
        return Err(AppError::InvalidInput(
            "Too many port forwarding rules (max 50)".to_string(),
        ));
    }
    let mut seen_ids: Vec<String> = Vec::new();
    let mut normalized = Vec::new();
    for rule in rules {
        let bind_host = rule.bind_host.trim().to_string();
        if bind_host.is_empty() {
            return Err(AppError::InvalidInput(
                "Port forwarding listen host cannot be empty".to_string(),
            ));
        }
        let target_host = rule
            .target_host
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);
        let target_port = rule.target_port.filter(|port| *port > 0);
        if matches!(rule.kind, ForwardKind::Local | ForwardKind::Remote)
            && (target_host.is_none() || target_port.is_none())
        {
            return Err(AppError::InvalidInput(
                "Port forwarding target is required".to_string(),
            ));
        }
        let mut id = rule.id.trim().to_string();
        if id.is_empty() || seen_ids.iter().any(|existing| existing == &id) {
            id = Uuid::new_v4().to_string();
        }
        seen_ids.push(id.clone());
        normalized.push(PortForwardConfig {
            id,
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
    Ok(normalized)
}

#[cfg(test)]
mod profile_forward_tests {
    use super::*;

    fn rule(kind: ForwardKind, target: Option<(&str, u16)>) -> PortForwardConfig {
        PortForwardConfig {
            id: String::new(),
            kind,
            bind_host: " 127.0.0.1 ".to_string(),
            bind_port: 8080,
            target_host: target.map(|(host, _)| host.to_string()),
            target_port: target.map(|(_, port)| port),
        }
    }

    #[test]
    fn normalizes_forward_rules_and_clears_dynamic_targets() {
        let rules = normalize_port_forwards(vec![
            rule(ForwardKind::Local, Some(("127.0.0.1", 80))),
            rule(ForwardKind::Dynamic, Some(("ignored", 1))),
        ])
        .unwrap();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].bind_host, "127.0.0.1");
        assert!(!rules[0].id.is_empty());
        assert!(rules[1].target_host.is_none());
        assert!(rules[1].target_port.is_none());
    }

    #[test]
    fn rejects_forward_rules_without_target() {
        assert!(normalize_port_forwards(vec![rule(ForwardKind::Local, None)]).is_err());
        assert!(normalize_port_forwards(vec![rule(ForwardKind::Remote, None)]).is_err());
    }

    #[test]
    fn replaces_duplicate_forward_ids() {
        let mut first = rule(ForwardKind::Local, Some(("127.0.0.1", 80)));
        first.id = "same".to_string();
        let mut second = rule(ForwardKind::Local, Some(("127.0.0.1", 81)));
        second.id = "same".to_string();
        let rules = normalize_port_forwards(vec![first, second]).unwrap();
        assert_ne!(rules[0].id, rules[1].id);
    }
}
