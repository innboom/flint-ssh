use serde::{Deserialize, Serialize};
use zeroize::ZeroizeOnDrop;

pub const LOCAL_PROFILE_ID: &str = "__local__";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthType {
    Password,
    PrivateKey,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_type: AuthType,
    pub private_key_path: Option<String>,
    pub save_secret: bool,
    /// Use the human login account for AI commands (default).
    #[serde(default = "default_true")]
    pub ai_share_account: bool,
    /// Dedicated AI login, used when `ai_share_account` is false.
    #[serde(default)]
    pub ai_username: String,
    /// Forwarding rules that start automatically after connecting.
    #[serde(default)]
    pub port_forwards: Vec<PortForwardConfig>,
    /// True only for the built-in synthetic local machine profile.
    #[serde(default)]
    pub is_local: bool,
}

/// Login name of the current user, for defaults that OpenSSH derives from it.
pub fn local_username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "local".to_string())
}

/// Builds the built-in non-deletable local machine profile.
pub fn local_server_profile() -> ServerProfile {
    ServerProfile {
        id: LOCAL_PROFILE_ID.to_string(),
        name: "Local Machine".to_string(),
        host: "localhost".to_string(),
        port: 0,
        username: local_username(),
        auth_type: AuthType::Password,
        private_key_path: None,
        save_secret: false,
        ai_share_account: true,
        ai_username: String::new(),
        port_forwards: Vec::new(),
        is_local: true,
    }
}

/// One explicit `Host` alias resolved from the user's `~/.ssh/config`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigHost {
    pub alias: String,
    /// `HostName`, or the alias when the block does not rename it.
    pub host_name: String,
    pub port: u16,
    pub user: String,
    /// `IdentityFile` paths expanded to absolute ones; empty when none is configured.
    pub identity_files: Vec<String>,
    /// Options in effect for this host that FlintSSH cannot apply, e.g. `ProxyJump`.
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigHosts {
    /// The file that was read, so the user can find it.
    pub path: String,
    pub hosts: Vec<SshConfigHost>,
    /// `Match` blocks were present; their options are not part of `hosts`.
    pub match_ignored: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortForwardConfig {
    #[serde(default)]
    pub id: String,
    pub kind: ForwardKind,
    pub bind_host: String,
    pub bind_port: u16,
    #[serde(default)]
    pub target_host: Option<String>,
    #[serde(default)]
    pub target_port: Option<u16>,
}

fn default_true() -> bool {
    true
}

fn redact_opt(opt: &Option<String>) -> &'static str {
    if opt.is_some() {
        "[REDACTED]"
    } else {
        "None"
    }
}

#[derive(Deserialize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct SaveProfileRequest {
    #[zeroize(skip)]
    pub id: Option<String>,
    #[zeroize(skip)]
    pub name: String,
    #[zeroize(skip)]
    pub host: String,
    #[zeroize(skip)]
    pub port: u16,
    #[zeroize(skip)]
    pub username: String,
    #[zeroize(skip)]
    pub auth_type: AuthType,
    #[zeroize(skip)]
    pub private_key_path: Option<String>,
    #[zeroize(skip)]
    pub save_secret: bool,
    pub secret: Option<String>,
    #[zeroize(skip)]
    pub clear_secret: bool,
    #[zeroize(skip)]
    #[serde(default = "default_true")]
    pub ai_share_account: bool,
    #[zeroize(skip)]
    #[serde(default)]
    pub ai_username: String,
    pub ai_secret: Option<String>,
    #[zeroize(skip)]
    #[serde(default)]
    pub clear_ai_secret: bool,
    #[zeroize(skip)]
    #[serde(default)]
    pub port_forwards: Vec<PortForwardConfig>,
}

#[derive(Clone, Deserialize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct ConnectRequest {
    #[zeroize(skip)]
    pub profile_id: Option<String>,
    #[zeroize(skip)]
    pub host: String,
    #[zeroize(skip)]
    pub port: u16,
    #[zeroize(skip)]
    pub username: String,
    #[zeroize(skip)]
    pub auth_type: AuthType,
    pub password: Option<String>,
    #[zeroize(skip)]
    pub private_key_path: Option<String>,
    pub passphrase: Option<String>,
    #[zeroize(skip)]
    #[serde(default = "default_true")]
    pub ai_share_account: bool,
    #[zeroize(skip)]
    #[serde(default)]
    pub ai_username: String,
    pub ai_password: Option<String>,
    #[zeroize(skip)]
    #[serde(default)]
    pub port_forwards: Vec<PortForwardConfig>,
    #[zeroize(skip)]
    pub trusted_fingerprint: Option<String>,
    #[zeroize(skip)]
    pub replace_host_key: bool,
    #[zeroize(skip)]
    pub cols: u32,
    #[zeroize(skip)]
    pub rows: u32,
}

impl std::fmt::Debug for SaveProfileRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaveProfileRequest")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("auth_type", &self.auth_type)
            .field("save_secret", &self.save_secret)
            .field("secret", &redact_opt(&self.secret))
            .field("ai_share_account", &self.ai_share_account)
            .field("ai_username", &self.ai_username)
            .field("ai_secret", &redact_opt(&self.ai_secret))
            .finish()
    }
}

impl std::fmt::Debug for ConnectRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectRequest")
            .field("profile_id", &self.profile_id)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("auth_type", &self.auth_type)
            .field("password", &redact_opt(&self.password))
            .field("private_key_path", &self.private_key_path)
            .field("passphrase", &redact_opt(&self.passphrase))
            .field("ai_share_account", &self.ai_share_account)
            .field("ai_username", &self.ai_username)
            .field("ai_password", &redact_opt(&self.ai_password))
            .field("cols", &self.cols)
            .field("rows", &self.rows)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub session_id: String,
    pub terminal_id: String,
    /// Empty when the server does not provide the SFTP subsystem.
    pub home_dir: String,
    pub sftp_available: bool,
    /// Non-fatal failures while starting profile-configured forwards.
    #[serde(default)]
    pub forward_warnings: Vec<String>,
    /// AI username when a dedicated AI account is configured.
    #[serde(default)]
    pub ai_account: Option<String>,
    /// True when AI commands use the human login account.
    #[serde(default = "default_true")]
    pub ai_shared: bool,
    /// Non-fatal failure while connecting the dedicated AI account.
    #[serde(default)]
    pub ai_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KnownHostEntry {
    pub host_port: String,
    pub key_type: String,
    pub fingerprint: String,
    pub trusted_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSettings {
    #[serde(default = "default_terminal_font_family")]
    pub font_family: String,
    #[serde(default = "default_terminal_font_size")]
    pub font_size: u8,
    #[serde(default = "default_terminal_cursor_style")]
    pub cursor_style: String,
    #[serde(default = "default_true")]
    pub cursor_blink: bool,
    #[serde(default = "default_terminal_color_scheme")]
    pub color_scheme: String,
    #[serde(default = "default_true")]
    pub command_completion: bool,
    #[serde(default)]
    pub local_independent: bool,
    #[serde(default)]
    pub local_mode: String,
    #[serde(default = "default_terminal_color_scheme")]
    pub local_color_scheme: String,
    #[serde(default = "default_true")]
    pub local_command_completion: bool,
}

fn default_terminal_font_family() -> String {
    "jetbrains".to_string()
}

fn default_terminal_font_size() -> u8 {
    14
}

fn default_terminal_cursor_style() -> String {
    "bar".to_string()
}

fn default_terminal_color_scheme() -> String {
    "follow".to_string()
}

fn sanitize_color_scheme(value: &str) -> String {
    match value {
        "native"
        | "antigravity_dark"
        | "antigravity_light"
        | "tokyo_night"
        | "one_dark"
        | "catppuccin_mocha"
        | "github_light" => value,
        _ => "follow",
    }
    .to_string()
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_family: default_terminal_font_family(),
            font_size: default_terminal_font_size(),
            cursor_style: default_terminal_cursor_style(),
            cursor_blink: true,
            color_scheme: default_terminal_color_scheme(),
            command_completion: true,
            local_independent: false,
            local_mode: "follow".to_string(),
            local_color_scheme: default_terminal_color_scheme(),
            local_command_completion: true,
        }
    }
}

impl TerminalSettings {
    pub fn sanitized(mut self) -> Self {
        self.font_family = match self.font_family.as_str() {
            "sf_mono" | "fira_code" | "cascadia" | "system" => self.font_family.as_str(),
            _ => "jetbrains",
        }
        .to_string();
        self.font_size = self.font_size.clamp(11, 22);
        self.cursor_style = match self.cursor_style.as_str() {
            "block" | "underline" => self.cursor_style.as_str(),
            _ => "bar",
        }
        .to_string();
        self.color_scheme = sanitize_color_scheme(&self.color_scheme);
        self.local_mode = match self.local_mode.as_str() {
            "native" => "native",
            _ => "follow",
        }
        .to_string();
        self.local_independent = false;
        self.local_color_scheme = sanitize_color_scheme(&self.local_color_scheme);
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: String,
    /// Preferred UI locale; `None` follows the system language.
    /// Missing in settings files written before the locale setting existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    /// How strictly the AI must ask before running a command:
    /// `confirm` (always ask), `smart` (read-only commands run automatically),
    /// or `auto` (everything runs automatically).
    #[serde(default = "default_ai_permission")]
    pub ai_permission: String,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub terminal: TerminalSettings,
}

fn default_ai_permission() -> String {
    "confirm".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            locale: None,
            ai_permission: default_ai_permission(),
            auto_check_updates: true,
            terminal: TerminalSettings::default(),
        }
    }
}

impl AppSettings {
    /// Falls back to defaults for values this version does not understand.
    pub fn sanitized(mut self) -> Self {
        self.theme = match self.theme.as_str() {
            "light" => "light",
            "system" => "system",
            _ => "dark",
        }
        .to_string();
        self.locale = match self.locale.as_deref() {
            Some("zh-CN") => Some("zh-CN".to_string()),
            Some("en-US") => Some("en-US".to_string()),
            _ => None,
        };
        self.ai_permission = match self.ai_permission.as_str() {
            "smart" => "smart",
            "auto" => "auto",
            _ => "confirm",
        }
        .to_string();
        self.terminal = self.terminal.sanitized();
        self
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalCloseReason {
    RemoteClosed,
    WriteFailed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
pub enum TerminalEvent {
    #[serde(rename_all = "camelCase")]
    Data { data_b64: String },
    /// `reason` is a stable key for the frontend to localize; `cause` carries
    /// the raw transport error when a write failed.
    #[serde(rename_all = "camelCase")]
    Closed {
        reason: TerminalCloseReason,
        cause: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub permissions: String,
    pub modified_ts: Option<u64>,
}

/// Upper bound (2 MiB) for loading a file into the in-app text editor.
pub const MAX_EDIT_FILE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    pub path: String,
    /// File text normalized to `\n` line endings for editing.
    pub content: String,
    pub size: u64,
    /// Original line-ending style: `"lf"` or `"crlf"`.
    pub line_ending: String,
    /// True when invalid UTF-8 sequences had to be replaced with `U+FFFD`.
    pub lossy_decoded: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Running,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgress {
    pub transfer_id: String,
    pub direction: TransferDirection,
    pub file_name: String,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub speed_bps: f64,
    pub status: TransferStatus,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// AI assistant
// ---------------------------------------------------------------------------

pub const DEFAULT_AI_BASE_URL: &str = "https://api.deepseek.com/v1";
pub const DEFAULT_AI_MODEL: &str = "deepseek-chat";

/// Persisted AI settings. The API key lives in the encrypted secret vault,
/// never in this file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderEntry {
    pub id: String,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    #[serde(default = "default_ai_base_url")]
    pub base_url: String,
    #[serde(default = "default_ai_model")]
    pub model: String,
    #[serde(default)]
    pub active_provider: Option<String>,
    #[serde(default)]
    pub providers: Vec<AiProviderEntry>,
}

fn default_ai_base_url() -> String {
    DEFAULT_AI_BASE_URL.to_string()
}

fn default_ai_model() -> String {
    DEFAULT_AI_MODEL.to_string()
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            base_url: default_ai_base_url(),
            model: default_ai_model(),
            active_provider: None,
            providers: Vec::new(),
        }
    }
}

impl AiSettings {
    /// Trims user input and falls back to defaults for values written by an
    /// older version or left empty.
    pub fn sanitized(mut self) -> Self {
        self.base_url = self.base_url.trim().trim_end_matches('/').to_string();
        if self.base_url.is_empty() {
            self.base_url = default_ai_base_url();
        }
        self.model = self.model.trim().to_string();
        if self.model.is_empty() {
            self.model = default_ai_model();
        }
        self.active_provider = self
            .active_provider
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        for entry in &mut self.providers {
            entry.id = entry.id.trim().to_string();
            entry.base_url = entry.base_url.trim().trim_end_matches('/').to_string();
            entry.model = entry.model.trim().to_string();
            entry.models = entry
                .models
                .iter()
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .collect();
        }
        self.providers
            .retain(|entry| !entry.id.is_empty() && !entry.base_url.is_empty() && !entry.model.is_empty());
        self
    }
}

/// Public per-provider configuration returned to the frontend.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderConfig {
    pub id: String,
    pub base_url: String,
    pub model: String,
    pub models: Vec<String>,
    pub has_api_key: bool,
}

/// What the frontend may know about the AI configuration.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiConfig {
    pub active_provider: String,
    pub base_url: String,
    pub model: String,
    /// Whether a key is stored; the key itself never leaves the backend.
    pub has_api_key: bool,
    pub providers: Vec<AiProviderConfig>,
}

#[derive(Deserialize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct SaveAiConfigRequest {
    #[zeroize(skip)]
    #[serde(default)]
    pub provider_id: Option<String>,
    #[zeroize(skip)]
    pub base_url: String,
    #[zeroize(skip)]
    pub model: String,
    #[zeroize(skip)]
    #[serde(default)]
    pub models: Option<Vec<String>>,
    #[zeroize(skip)]
    #[serde(default = "default_true")]
    pub activate: bool,
    pub api_key: Option<String>,
    #[zeroize(skip)]
    pub clear_api_key: bool,
}

impl std::fmt::Debug for SaveAiConfigRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaveAiConfigRequest")
            .field("provider_id", &self.provider_id)
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("activate", &self.activate)
            .field("api_key", &redact_opt(&self.api_key))
            .field("clear_api_key", &self.clear_api_key)
            .finish()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiServerRef {
    pub name: String,
    pub host: String,
    pub username: String,
}

/// Project + server context the model needs to reason about a workspace.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiContext {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub servers: Vec<AiServerRef>,
    #[serde(default)]
    pub active_server: Option<String>,
    pub host: String,
    pub username: String,
    pub home_dir: String,
    pub current_path: String,
    /// Dedicated AI login, when one is configured.
    #[serde(default)]
    pub ai_username: Option<String>,
    /// True when AI commands use the human login account.
    #[serde(default = "default_true")]
    pub ai_shared: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiChatRequest {
    /// Correlates this request with a later `ai_cancel`.
    pub request_id: String,
    /// OpenAI-format chat history, owned by the frontend.
    pub messages: Vec<serde_json::Value>,
    pub context: Option<AiContext>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiToolCall {
    pub id: String,
    pub name: String,
    /// Raw JSON string, exactly as the model produced it.
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
pub enum AiEvent {
    #[serde(rename_all = "camelCase")]
    Delta { text: String },
}

/// Final assistant message for one turn; the deltas were already streamed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiChatResult {
    pub content: String,
    pub tool_calls: Vec<AiToolCall>,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
pub enum ExecOutputEvent {
    #[serde(rename_all = "camelCase")]
    Stdout { text: String },
    #[serde(rename_all = "camelCase")]
    Stderr { text: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i64>,
    pub truncated: bool,
    pub timed_out: bool,
}


// ---------------------------------------------------------------------------
// Projects and AI chat history
// ---------------------------------------------------------------------------

/// A project groups several servers that are deployed together.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub server_ids: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProjectRequest {
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub server_ids: Vec<String>,
}

/// One AI conversation. `messages` stays opaque to the backend: it is the UI
/// message list (including tool cards), so a restored chat renders as it was.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSession {
    pub id: String,
    pub project_id: String,
    pub title: String,
    #[serde(default)]
    pub messages: Vec<serde_json::Value>,
    /// Filled by the backend when a new conversation is saved; accepted as
    /// missing so the frontend does not have to send timestamps.
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSessionSummary {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub updated_at: String,
    pub message_count: usize,
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_session_accepts_missing_timestamps() {
        let session: ChatSession = serde_json::from_value(serde_json::json!({
            "id": "chat-1",
            "projectId": "proj-1",
            "title": "新对话",
            "messages": []
        }))
        .unwrap();
        assert_eq!(session.id, "chat-1");
        assert_eq!(session.project_id, "proj-1");
        assert!(session.created_at.is_empty());
        assert!(session.updated_at.is_empty());
    }

    #[test]
    fn secret_carrying_requests_redact_sensitive_fields_in_debug() {
        let conn = ConnectRequest {
            profile_id: None,
            host: "10.0.0.1".into(),
            port: 22,
            username: "admin".into(),
            auth_type: AuthType::Password,
            password: Some("super-secret-pw".into()),
            private_key_path: None,
            passphrase: Some("super-secret-passphrase".into()),
            ai_share_account: false,
            ai_username: "ai".into(),
            ai_password: Some("super-secret-ai-pw".into()),
            port_forwards: vec![],
            trusted_fingerprint: None,
            replace_host_key: false,
            cols: 80,
            rows: 24,
        };
        let dbg_conn = format!("{conn:?}");
        assert!(!dbg_conn.contains("super-secret"));
        assert!(dbg_conn.contains("[REDACTED]"));

        let ai_req = SaveAiConfigRequest {
            provider_id: Some("openai".into()),
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-4.1".into(),
            models: None,
            activate: true,
            api_key: Some("sk-live-secret-token".into()),
            clear_api_key: false,
        };
        let dbg_ai = format!("{ai_req:?}");
        assert!(!dbg_ai.contains("sk-live-secret-token"));
        assert!(dbg_ai.contains("[REDACTED]"));

        let exp_req = BackupExportRequest {
            file_path: "backup.json".into(),
            include_secrets: true,
            passphrase: Some("vault-export-secret".into()),
        };
        let dbg_exp = format!("{exp_req:?}");
        assert!(!dbg_exp.contains("vault-export-secret"));
        assert!(dbg_exp.contains("[REDACTED]"));
    }
}


// ---------------------------------------------------------------------------
// Custom command library
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandScope {
    /// Available on every server.
    Global,
    /// Only offered when the terminal belongs to one of `server_ids`.
    Server,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCommand {
    pub id: String,
    #[serde(default)]
    pub alias: String,
    pub command: String,
    pub scope: CommandScope,
    #[serde(default)]
    pub server_ids: Vec<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCustomCommandRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub alias: Option<String>,
    pub command: String,
    pub scope: CommandScope,
    #[serde(default)]
    pub server_ids: Vec<String>,
}


// ---------------------------------------------------------------------------
// SSH port forwarding
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForwardKind {
    /// Local listening port -> target reachable from the SSH server.
    Local,
    /// Port listening on the SSH server -> target reachable from this machine.
    Remote,
    /// Local SOCKS5 proxy over the SSH connection.
    Dynamic,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortForwardInfo {
    pub id: String,
    pub session_id: String,
    pub kind: ForwardKind,
    pub bind_host: String,
    pub bind_port: u16,
    pub target_host: Option<String>,
    pub target_port: Option<u16>,
    pub active: bool,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartForwardRequest {
    pub session_id: String,
    pub kind: ForwardKind,
    #[serde(default = "default_forward_bind_host")]
    pub bind_host: String,
    pub bind_port: u16,
    #[serde(default)]
    pub target_host: Option<String>,
    #[serde(default)]
    pub target_port: Option<u16>,
}

fn default_forward_bind_host() -> String {
    "127.0.0.1".to_string()
}

// ---------------------------------------------------------------------------
// Backup export / import
// ---------------------------------------------------------------------------

pub const BACKUP_FORMAT: &str = "flintssh-backup";
pub const LEGACY_BACKUP_FORMAT: &str = "fluxssh-backup";
pub const BACKUP_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptedBackupSecrets {
    pub kdf: String,
    pub iterations: u32,
    pub salt_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSecretsPayload {
    #[serde(default)]
    pub profile_secrets: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub profile_ai_secrets: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub ai_provider_keys: std::collections::HashMap<String, String>,
}

impl std::fmt::Debug for BackupSecretsPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupSecretsPayload")
            .field("profile_secrets_count", &self.profile_secrets.len())
            .field("profile_ai_secrets_count", &self.profile_ai_secrets.len())
            .field("ai_provider_keys_count", &self.ai_provider_keys.len())
            .finish()
    }
}

impl Drop for BackupSecretsPayload {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        for value in self.profile_secrets.values_mut() {
            value.zeroize();
        }
        for value in self.profile_ai_secrets.values_mut() {
            value.zeroize();
        }
        for value in self.ai_provider_keys.values_mut() {
            value.zeroize();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupBundle {
    pub format: String,
    pub version: u32,
    pub exported_at: String,
    #[serde(default)]
    pub encrypted: bool,
    #[serde(default)]
    pub profiles: Vec<ServerProfile>,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub custom_commands: Vec<CustomCommand>,
    #[serde(default)]
    pub known_hosts: Vec<KnownHostEntry>,
    #[serde(default)]
    pub settings: Option<AppSettings>,
    #[serde(default)]
    pub ai_settings: Option<AiSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted_secrets: Option<EncryptedBackupSecrets>,
}

#[derive(Deserialize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct BackupExportRequest {
    #[zeroize(skip)]
    pub file_path: String,
    #[zeroize(skip)]
    pub include_secrets: bool,
    pub passphrase: Option<String>,
}

impl std::fmt::Debug for BackupExportRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupExportRequest")
            .field("file_path", &self.file_path)
            .field("include_secrets", &self.include_secrets)
            .field("passphrase", &redact_opt(&self.passphrase))
            .finish()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupExportResult {
    pub profile_count: usize,
    pub project_count: usize,
    pub command_count: usize,
    pub known_host_count: usize,
    pub ai_provider_count: usize,
    pub secret_count: usize,
    pub encrypted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPreview {
    pub version: u32,
    pub exported_at: String,
    pub encrypted: bool,
    pub profile_count: usize,
    pub project_count: usize,
    pub command_count: usize,
    pub known_host_count: usize,
    pub has_settings: bool,
    pub has_ai_settings: bool,
    pub ai_provider_count: usize,
}

#[derive(Deserialize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportRequest {
    #[zeroize(skip)]
    pub file_path: String,
    pub passphrase: Option<String>,
    #[zeroize(skip)]
    #[serde(default)]
    pub skip_secrets: bool,
    #[zeroize(skip)]
    #[serde(default)]
    pub overwrite_settings: bool,
}

impl std::fmt::Debug for BackupImportRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BackupImportRequest")
            .field("file_path", &self.file_path)
            .field("passphrase", &redact_opt(&self.passphrase))
            .field("skip_secrets", &self.skip_secrets)
            .field("overwrite_settings", &self.overwrite_settings)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportResult {
    pub servers_added: usize,
    pub projects_added: usize,
    pub commands_added: usize,
    pub known_hosts_added: usize,
    pub secrets_imported: usize,
    pub ai_providers_added: usize,
    pub settings_applied: bool,
    pub ai_settings_applied: bool,
}
