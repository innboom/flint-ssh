use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use tokio::runtime::Runtime;
use tokio::sync::{mpsc, oneshot};

use crate::ai_presets::{AiChatMessage, AiTerminalEntry, AiToolCallState};
use crate::backend::AppBackend;
use crate::completion::CommandSuggestion;
use crate::error::AppError;
use crate::models::{
    AiConfig, AiEvent, AppSettings, BackupExportResult, BackupImportResult, BackupPreview,
    ChatSession, ChatSessionSummary, ConnectRequest, CustomCommand, ExecOutputEvent,
    ExecResult, FileContent, KnownHostEntry, PortForwardConfig, PortForwardInfo, Project,
    ServerProfile, SessionInfo, SftpEntry, SshConfigHosts, TerminalEvent, TransferProgress,
};
use crate::ssh::sftp::SftpDirListing;
use crate::terminal::TerminalEmulator;
use crate::theme::AppThemeMode;
use crate::ui::{ai_ctrl, modals_ctrl, render, sftp_ctrl, terminal_ctrl};
use crate::updater::UpdateReleaseInfo;

slint::include_modules!();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolDecision {
    Run,
    Reject,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiPhase {
    Idle,
    Streaming,
    Approving,
    Executing,
}

#[derive(Debug, Clone)]
pub struct PaletteState {
    pub prefix: String,
    pub leading: String,
    pub items: Vec<CommandSuggestion>,
    pub index: usize,
    pub user_selected: bool,
}

pub struct TerminalTabState {
    pub terminal_id: String,
    pub title: Option<String>,
    pub seq: usize,
    pub status: String, // "connected" | "disconnected"
    pub emu: TerminalEmulator,
    pub server_commands: Option<Vec<String>>,
    pub server_commands_loading: bool,
    pub palette: Option<PaletteState>,
    pub resize_nonce: u64,
}

#[derive(Debug, Clone)]
pub struct SftpTreeState {
    pub expanded_paths: HashSet<String>,
    pub children_map: HashMap<String, Vec<SftpEntry>>,
    pub loading_paths: HashSet<String>,
    pub error_paths: HashMap<String, String>,
    pub show_hidden: bool,
}

impl Default for SftpTreeState {
    fn default() -> Self {
        let mut expanded = HashSet::new();
        expanded.insert("/".to_string());
        Self {
            expanded_paths: expanded,
            children_map: HashMap::new(),
            loading_paths: HashSet::new(),
            error_paths: HashMap::new(),
            show_hidden: false,
        }
    }
}

pub struct SessionTabState {
    pub tab_id: String,
    pub session_id: String,
    pub profile_id: Option<String>,
    pub project_id: Option<String>,
    pub title: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub home_dir: String,
    pub current_path: String,
    pub status: String, // "connected" | "connecting" | "disconnected"
    pub is_local: bool,
    pub sftp_available: bool,
    pub ai_account: Option<String>,
    pub ai_shared: bool,
    pub terminals: Vec<TerminalTabState>,
    pub active_terminal_id: String,
    pub sftp_tree: SftpTreeState,
    pub sftp_entries: Vec<SftpEntry>,
    pub sftp_loading: bool,
    pub sftp_error: Option<String>,
    pub sftp_show_tree: bool,
    pub sftp_show_hidden: bool,
}

#[derive(Debug, Clone)]
pub enum ConnModalMode {
    Quick,
    Create,
    Edit { profile_id: String },
    PromptSecret { profile_id: String, initial_error: Option<Arc<AppError>> },
}

#[derive(Debug, Clone)]
pub struct ConnModalData {
    pub mode: ConnModalMode,
    pub profile_id: Option<String>,
    pub port_forwards: Vec<PortForwardConfig>,
    pub ssh_config: Option<SshConfigHosts>,
    pub skipped_options: Vec<String>,
    pub busy: bool,
    pub has_existing_secret: bool,
    pub has_existing_ai_secret: bool,
    pub error: Option<String>,
    pub active_connect_id: u64,
}

#[derive(Debug, Clone)]
pub struct HostKeyPromptData {
    pub is_changed: bool,
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub expected_fingerprint: Option<String>,
    pub fingerprint: String,
    pub known_algorithms: Vec<String>,
    pub req: ConnectRequest,
    pub pending_profile_id: Option<String>,
    pub target_tab_id: Option<String>,
    pub target_project_id: Option<String>,
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    DeleteProfile(ServerProfile),
    DeleteProject(Project),
    DeleteChat { project_id: String, chat_id: String },
    DeleteCustomCommand(CustomCommand),
    SftpDelete { session_id: String, path: String, is_dir: bool },
    SftpOverwriteUpload { session_id: String, local_paths: Vec<String>, remote_dir: String },
    DiscardEditorChanges { reload: bool },
}

#[derive(Debug, Clone)]
pub enum TextPromptAction {
    SftpMkdir { session_id: String, parent_dir: String },
    SftpCreateFile { session_id: String, parent_dir: String },
    SftpRename { session_id: String, old_path: String },
}

#[derive(Debug, Clone)]
pub struct FileEditorState {
    pub request_id: u64,
    pub session_id: String,
    pub server_title: String,
    pub path: String,
    pub file_name: String,
    pub saved_content: String,
    pub saved_line_ending: String,
    pub line_ending: String,
    pub lossy_decoded: bool,
    pub has_loaded_once: bool,
    pub dirty: bool,
    pub loading: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub line_count: usize,
    pub byte_len: u64,
    pub find_open: bool,
    pub find_matches: Vec<(usize, usize)>,
    pub find_index: usize,
    pub find_jumped: bool,
}

#[derive(Debug, Clone)]
pub enum BackupMode {
    Export,
    Import { file_path: String, preview: BackupPreview },
}

#[derive(Debug, Clone)]
pub enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available(UpdateReleaseInfo),
    Downloading {
        info: UpdateReleaseInfo,
        downloaded: u64,
        total: u64,
        cancel: tokio_util::sync::CancellationToken,
    },
    ReadyToRestart {
        info: UpdateReleaseInfo,
        staged_path: std::path::PathBuf,
    },
}

#[derive(Debug, Clone)]
pub struct UpdateUiState {
    pub phase: UpdatePhase,
    pub error: Option<String>,
    pub check_nonce: u64,
}

impl Default for UpdateUiState {
    fn default() -> Self {
        Self {
            phase: UpdatePhase::Idle,
            error: None,
            check_nonce: 0,
        }
    }
}

pub struct UiState {
    pub backend: Arc<AppBackend>,
    pub rt: Arc<Runtime>,
    pub weak: slint::Weak<AppWindow>,
    pub ui_tx: mpsc::UnboundedSender<UiMsg>,

    pub settings: AppSettings,
    pub ai_config: Option<AiConfig>,
    pub profiles: Vec<ServerProfile>,
    pub projects: Vec<Project>,
    pub custom_commands: Vec<CustomCommand>,
    pub known_hosts: Vec<KnownHostEntry>,

    pub active_project_id: Option<String>,
    pub collapsed_projects: HashSet<String>,
    pub chats_by_project: HashMap<String, Vec<ChatSessionSummary>>,
    pub active_chat_id: Option<String>,
    pub messages_by_chat: HashMap<String, Vec<AiChatMessage>>,
    pub ai_terminal_entries_by_project: HashMap<String, Vec<AiTerminalEntry>>,

    pub tabs: Vec<SessionTabState>,
    pub active_tab_id: Option<String>,
    pub connecting_profiles: HashSet<String>,
    pub connecting_all: bool,
    pub reconnecting_tab: Option<String>,

    // Terminal UI ephemera
    pub term_cols: u16,
    pub term_rows: u16,
    pub cursor_blink_phase: bool,
    pub copied_recently: bool,
    pub clipboard_toast_nonce: u64,

    // AI loop runtime
    pub ai_phase: AiPhase,
    pub ai_run_id: u64,
    pub ai_active_request_id: Option<String>,
    pub ai_abort: bool,
    pub ai_pending_decision: Option<oneshot::Sender<ToolDecision>>,
    pub ai_pending_call_id: Option<String>,

    // SFTP transfers (global across tabs, newest last like TransferBar)
    pub transfers: Vec<TransferProgress>,

    // Modals & Popups
    pub active_modal: Option<String>,
    pub file_editor: Option<FileEditorState>,
    pub editor_word_wrap: bool,
    pub editor_font_size: i32,
    pub conn_modal: Option<ConnModalData>,
    pub editing_project_id: Option<String>,
    pub proj_selected_servers: HashSet<String>,
    pub editing_command_id: Option<String>,
    pub cmd_selected_servers: HashSet<String>,
    pub forward_session_id: Option<String>,
    pub forward_active_list: Vec<PortForwardInfo>,
    pub host_key_prompt: Option<HostKeyPromptData>,
    pub qs_selected_index: usize,
    pub qs_results: Vec<(String, String, String)>, // (kind, id, project_id)
    pub ai_set_selected_provider: String,
    pub ai_set_fetched_models: Vec<String>,
    pub backup_mode: Option<BackupMode>,
    pub update: UpdateUiState,
    pub confirm_state: Option<ConfirmAction>,
    pub text_prompt_state: Option<TextPromptAction>,
    pub toast_nonce: u64,
    pub next_seq: u64,
    pub needs_terminal_redraw: bool,
    pub app_theme_override: Option<AppThemeMode>,
}

pub enum UiMsg {
    TerminalEvent {
        session_id: String,
        terminal_id: String,
        event: TerminalEvent,
    },
    TerminalOpened {
        tab_id: String,
        session_id: String,
        terminal_id: String,
        cols: u16,
        rows: u16,
        rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<TerminalEvent>>>>,
    },
    ConnectSuccess {
        connect_id: u64,
        profile_id: Option<String>,
        project_id: Option<String>,
        replace_tab_id: Option<String>,
        req: ConnectRequest,
        info: SessionInfo,
        title: String,
        is_local: bool,
        profile_forwards: Vec<PortForwardConfig>,
        event_sink: crate::events::EventSink<TerminalEvent>,
        rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<TerminalEvent>>>>,
    },
    ConnectError {
        connect_id: u64,
        profile_id: Option<String>,
        replace_tab_id: Option<String>,
        target_project_id: Option<String>,
        req: ConnectRequest,
        err: AppError,
    },
    ServerCommandsLoaded {
        session_id: String,
        terminal_id: String,
        commands: Vec<String>,
    },
    SftpListing {
        session_id: String,
        path: String,
        result: Result<SftpDirListing, AppError>,
    },
    SftpTreeListing {
        session_id: String,
        path: String,
        result: Result<SftpDirListing, AppError>,
    },
    SftpOpDone {
        session_id: String,
        refresh_dir: Option<String>,
        error: Option<AppError>,
    },
    SftpFileCreated {
        session_id: String,
        parent_dir: String,
        result: Result<String, AppError>,
    },
    SftpFileLoaded {
        request_id: u64,
        session_id: String,
        path: String,
        result: Result<FileContent, AppError>,
    },
    SftpFileSaved {
        request_id: u64,
        session_id: String,
        path: String,
        saved_text: String,
        saved_line_ending: String,
        byte_len: u64,
        error: Option<AppError>,
    },
    SftpUploadExistingCheck {
        session_id: String,
        remote_dir: String,
        local_paths: Vec<String>,
        conflicts: Vec<String>,
    },
    TransferUpdated(TransferProgress),
    ForwardsListed {
        session_id: String,
        list: Vec<PortForwardInfo>,
    },
    ForwardOpDone {
        session_id: String,
        error: Option<AppError>,
    },
    AiEvent {
        run_id: u64,
        msg_id: String,
        event: AiEvent,
    },
    AiTurnResult {
        run_id: u64,
        assistant_id: String,
        wire: Vec<serde_json::Value>,
        content: String,
        tool_calls: Vec<crate::models::AiToolCall>,
        error: Option<AppError>,
    },
    AiToolOutput {
        run_id: u64,
        call_id: String,
        event: ExecOutputEvent,
    },
    AiToolDone {
        run_id: u64,
        assistant_id: String,
        call: AiToolCallState,
        result: Result<ExecResult, AppError>,
    },
    AiModelsFetched {
        provider_id: String,
        result: Result<Vec<String>, AppError>,
    },
    BackupInspectDone {
        file_path: String,
        result: Result<BackupPreview, AppError>,
    },
    BackupExportDone(Result<BackupExportResult, AppError>),
    BackupImportDone(Result<BackupImportResult, AppError>),
    UpdateCheckDone {
        nonce: u64,
        silent: bool,
        result: Result<Option<UpdateReleaseInfo>, AppError>,
    },
    UpdateDownloadProgress {
        downloaded: u64,
        total: u64,
    },
    UpdateDownloadDone {
        info: UpdateReleaseInfo,
        result: Result<std::path::PathBuf, AppError>,
    },
    ChatLoaded {
        project_id: String,
        chat: ChatSession,
    },
    ProjectChatsLoaded {
        project_id: String,
        chats: Vec<ChatSessionSummary>,
    },
    ShowToast {
        message: String,
        is_error: bool,
    },
    ClearToast {
        nonce: u64,
    },
    ResizePtyIfCurrent {
        session_id: String,
        terminal_id: String,
        cols: u16,
        rows: u16,
        nonce: u64,
    },
    ClearCopiedRecently {
        nonce: u64,
    },
}

impl UiState {
    pub fn locale(&self) -> crate::i18n::Locale {
        crate::i18n::resolve_locale(self.settings.locale.as_deref())
    }

    pub fn app_theme(&self) -> AppThemeMode {
        match self.settings.theme.as_str() {
            "light" => AppThemeMode::Light,
            "dark" => AppThemeMode::Dark,
            _ => self.app_theme_override.unwrap_or(AppThemeMode::Dark),
        }
    }

    pub fn notify_msg(&self, msg: UiMsg) {
        let _ = self.ui_tx.send(msg);
        let _ = slint::invoke_from_event_loop(|| {});
    }

    pub fn active_tab(&self) -> Option<&SessionTabState> {
        let id = self.active_tab_id.as_deref()?;
        self.tabs.iter().find(|t| t.tab_id == id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut SessionTabState> {
        let id = self.active_tab_id.clone()?;
        self.tabs.iter_mut().find(|t| t.tab_id == id)
    }

    pub fn tab_by_session_mut(&mut self, session_id: &str) -> Option<&mut SessionTabState> {
        self.tabs.iter_mut().find(|t| t.session_id == session_id)
    }

    pub fn show_toast(&mut self, message: impl Into<String>, is_error: bool) {
        let message = message.into();
        self.toast_nonce += 1;
        let nonce = self.toast_nonce;
        if let Some(app) = self.weak.upgrade() {
            app.set_toast_message(message.into());
            app.set_toast_is_error(is_error);
        }
        let tx = self.ui_tx.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            let _ = tx.send(UiMsg::ClearToast { nonce });
            let _ = slint::invoke_from_event_loop(|| {});
        });
    }
}

pub fn run() {
    crate::updater::cleanup_previous_update_artifacts();

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to build tokio runtime"),
    );
    let backend = Arc::new(AppBackend::open_default().expect("failed to initialize FlintSSH storage"));

    let app = AppWindow::new().expect("failed to create FlintSSH window");
    let _ = slint::set_xdg_app_id("flint-ssh");
    let weak = app.as_weak();
    let (ui_tx, mut ui_rx) = mpsc::unbounded_channel::<UiMsg>();

    let settings = backend.get_settings().unwrap_or_default();
    let ai_config = backend.ai_get_config().ok();
    let profiles = backend.list_profiles().unwrap_or_default();
    let projects = backend.list_projects().unwrap_or_default();
    let custom_commands = backend.list_custom_commands().unwrap_or_default();
    let known_hosts = backend.list_known_hosts().unwrap_or_default();

    let active_project_id = projects.first().map(|p| p.id.clone());
    let mut chats_by_project = HashMap::new();
    let mut active_chat_id = None;
    let mut messages_by_chat = HashMap::new();
    for p in &projects {
        if let Ok(list) = backend.list_chat_sessions(&p.id) {
            if active_project_id.as_deref() == Some(p.id.as_str()) {
                if let Some(first) = list.first() {
                    active_chat_id = Some(first.id.clone());
                    if let Ok(session) = backend.get_chat_session(&first.id) {
                        messages_by_chat.insert(
                            first.id.clone(),
                            crate::ai_presets::normalize_chat_messages(&session.messages),
                        );
                    }
                }
            }
            chats_by_project.insert(p.id.clone(), list);
        }
    }

    let state = Rc::new(RefCell::new(UiState {
        backend,
        rt,
        weak: weak.clone(),
        ui_tx,
        settings,
        ai_config,
        profiles,
        projects,
        custom_commands,
        known_hosts,
        active_project_id,
        collapsed_projects: HashSet::new(),
        chats_by_project,
        active_chat_id,
        messages_by_chat,
        ai_terminal_entries_by_project: HashMap::new(),
        tabs: Vec::new(),
        active_tab_id: None,
        connecting_profiles: HashSet::new(),
        connecting_all: false,
        reconnecting_tab: None,
        term_cols: 80,
        term_rows: 24,
        cursor_blink_phase: true,
        copied_recently: false,
        clipboard_toast_nonce: 0,
        ai_phase: AiPhase::Idle,
        ai_run_id: 0,
        ai_active_request_id: None,
        ai_abort: false,
        ai_pending_decision: None,
        ai_pending_call_id: None,
        transfers: Vec::new(),
        active_modal: None,
        file_editor: None,
        editor_word_wrap: false,
        editor_font_size: 13,
        conn_modal: None,
        editing_project_id: None,
        proj_selected_servers: HashSet::new(),
        editing_command_id: None,
        cmd_selected_servers: HashSet::new(),
        forward_session_id: None,
        forward_active_list: Vec::new(),
        host_key_prompt: None,
        qs_selected_index: 0,
        qs_results: Vec::new(),
        ai_set_selected_provider: "deepseek".to_string(),
        ai_set_fetched_models: Vec::new(),
        backup_mode: None,
        update: UpdateUiState::default(),
        confirm_state: None,
        text_prompt_state: None,
        toast_nonce: 0,
        next_seq: 1,
        needs_terminal_redraw: false,
        app_theme_override: detect_windows_dark_mode(),
    }));

    // Initial UI sync
    {
        let mut st = state.borrow_mut();
        render::sync_all(&app, &mut st);
    }

    // Wire all callbacks across modules
    terminal_ctrl::bind(&app, &state);
    ai_ctrl::bind(&app, &state);
    sftp_ctrl::bind(&app, &state);
    modals_ctrl::bind(&app, &state);

    // Silent background update check 3s after launch when enabled
    {
        let mut st = state.borrow_mut();
        if st.settings.auto_check_updates {
            modals_ctrl::spawn_update_check(&mut st, true, std::time::Duration::from_secs(3));
        }
    }

    // Pump async messages + periodic terminal redraw/cursor blink via 33ms Slint timer
    let timer_state = state.clone();
    let timer = slint::Timer::default();
    let mut tick_count: u64 = 0;
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(33),
        move || {
            tick_count += 1;
            let mut batch = Vec::new();
            while let Ok(msg) = ui_rx.try_recv() {
                batch.push(msg);
                if batch.len() >= 128 {
                    break;
                }
            }
            let mut st = timer_state.borrow_mut();
            let had_msgs = !batch.is_empty();
            for msg in batch {
                handle_ui_msg(&mut st, msg);
            }

            // 300ms prompt check for closing active terminal blocks + 550ms cursor blink toggle
            if tick_count % 3 == 0 {
                if let Some(tab) = st.active_tab_mut() {
                    if let Some(term) = tab
                        .terminals
                        .iter_mut()
                        .find(|t| t.terminal_id == tab.active_terminal_id)
                    {
                        if term.emu.tick_block_close() {
                            st.needs_terminal_redraw = true;
                        }
                    }
                }
            }
            if tick_count % 16 == 0 {
                st.cursor_blink_phase = !st.cursor_blink_phase;
                if let Some(app) = st.weak.upgrade() {
                    let blink = st
                        .active_tab()
                        .map(|t| {
                            crate::theme::effective_terminal_config(
                                &st.settings.terminal,
                                t.is_local,
                                st.app_theme(),
                            )
                            .cursor_blink
                        })
                        .unwrap_or(true);
                    app.set_cursor_blink_phase(!blink || st.cursor_blink_phase);
                }
            }

            if (had_msgs || st.needs_terminal_redraw) && st.weak.upgrade().is_some() {
                let app = st.weak.upgrade().unwrap();
                if st.needs_terminal_redraw {
                    render::sync_terminal_viewport(&app, &mut st);
                    st.needs_terminal_redraw = false;
                }
            }
        },
    );

    // Keep timer alive for entire event loop lifetime
    let _timer_keepalive = timer;

    // Auto-connect active project saved servers on startup if configured?
    // Match App.tsx: if active project exists, leave connect cards ready (autoConnectProject runs when switching or clicking)
    app.run().expect("error while running FlintSSH");
}

fn detect_windows_dark_mode() -> Option<AppThemeMode> {
    #[cfg(windows)]
    {
        // Clean registry check could be added later; AppSettings default is "dark"
        return Some(AppThemeMode::Dark);
    }
    #[cfg(not(windows))]
    None
}

fn handle_ui_msg(st: &mut UiState, msg: UiMsg) {
    match msg {
        UiMsg::TerminalEvent {
            session_id,
            terminal_id,
            event,
        } => terminal_ctrl::on_terminal_event(st, &session_id, &terminal_id, event),
        UiMsg::TerminalOpened {
            tab_id,
            session_id,
            terminal_id,
            cols,
            rows,
            rx,
        } => {
            if let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tab_id) {
                let next_seq = tab.terminals.iter().map(|t| t.seq).max().unwrap_or(0) + 1;
                tab.terminals.push(TerminalTabState {
                    terminal_id: terminal_id.clone(),
                    title: None,
                    seq: next_seq,
                    status: "connected".to_string(),
                    emu: crate::terminal::TerminalEmulator::new(cols, rows),
                    server_commands: None,
                    server_commands_loading: false,
                    palette: None,
                    resize_nonce: 0,
                });
                tab.active_terminal_id = terminal_id.clone();
            }
            if let Some(rx_stream) = rx.lock().ok().and_then(|mut g| g.take()) {
                terminal_ctrl::spawn_terminal_reader(st, session_id, terminal_id, rx_stream);
            }
            if let Some(app) = st.weak.upgrade() {
                if st.active_tab_id.as_deref() == Some(tab_id.as_str()) {
                    render::sync_terminal_tabs(&app, st);
                    render::sync_terminal_viewport(&app, st);
                    app.invoke_focus_terminal_view();
                }
            }
        }
        UiMsg::ConnectSuccess {
            connect_id,
            profile_id,
            project_id,
            replace_tab_id,
            req,
            info,
            title,
            is_local,
            profile_forwards,
            event_sink,
            rx,
        } => {
            modals_ctrl::on_connect_success(
                st,
                connect_id,
                profile_id,
                project_id,
                replace_tab_id,
                req,
                info,
                title,
                is_local,
                profile_forwards,
                event_sink,
                rx,
            );
        }
        UiMsg::ConnectError {
            connect_id,
            profile_id,
            replace_tab_id,
            target_project_id,
            req,
            err,
        } => {
            modals_ctrl::on_connect_error(
                st,
                connect_id,
                profile_id,
                replace_tab_id,
                target_project_id,
                req,
                err,
            );
        }
        UiMsg::ServerCommandsLoaded {
            session_id,
            terminal_id,
            commands,
        } => {
            if let Some(tab) = st.tab_by_session_mut(&session_id) {
                if let Some(term) = tab
                    .terminals
                    .iter_mut()
                    .find(|t| t.terminal_id == terminal_id)
                {
                    term.server_commands = Some(commands);
                    term.server_commands_loading = false;
                }
            }
            terminal_ctrl::recompute_active_palette(st);
        }
        UiMsg::SftpListing {
            session_id,
            path,
            result,
        } => sftp_ctrl::on_sftp_listing(st, &session_id, &path, result),
        UiMsg::SftpTreeListing {
            session_id,
            path,
            result,
        } => sftp_ctrl::on_sftp_tree_listing(st, &session_id, &path, result),
        UiMsg::SftpOpDone {
            session_id,
            refresh_dir,
            error,
        } => sftp_ctrl::on_sftp_op_done(st, &session_id, refresh_dir, error),
        UiMsg::SftpFileCreated {
            session_id,
            parent_dir,
            result,
        } => sftp_ctrl::on_sftp_file_created(st, session_id, parent_dir, result),
        UiMsg::SftpFileLoaded {
            request_id,
            session_id,
            path,
            result,
        } => sftp_ctrl::on_sftp_file_loaded(st, request_id, &session_id, &path, result),
        UiMsg::SftpFileSaved {
            request_id,
            session_id,
            path,
            saved_text,
            saved_line_ending,
            byte_len,
            error,
        } => sftp_ctrl::on_sftp_file_saved(
            st,
            request_id,
            &session_id,
            &path,
            saved_text,
            saved_line_ending,
            byte_len,
            error,
        ),
        UiMsg::SftpUploadExistingCheck {
            session_id,
            remote_dir,
            local_paths,
            conflicts,
        } => sftp_ctrl::on_upload_existing_check(st, session_id, remote_dir, local_paths, conflicts),
        UiMsg::TransferUpdated(progress) => sftp_ctrl::on_transfer_updated(st, progress),
        UiMsg::ForwardsListed { session_id, list } => {
            if st.forward_session_id.as_deref() == Some(session_id.as_str()) {
                st.forward_active_list = list;
                if let Some(app) = st.weak.upgrade() {
                    render::sync_forward_modal(&app, st);
                }
            }
        }
        UiMsg::ForwardOpDone { session_id, error } => {
            if let Some(app) = st.weak.upgrade() {
                app.set_fwd_modal_busy(false);
                if let Some(err) = error {
                    let msg = crate::i18n::translate_error(st.locale(), &err);
                    app.set_fwd_modal_error(msg.into());
                } else {
                    modals_ctrl::refresh_port_forwards(st, session_id);
                }
            }
        }
        UiMsg::AiEvent {
            run_id,
            msg_id,
            event,
        } => ai_ctrl::on_ai_event(st, run_id, &msg_id, event),
        UiMsg::AiTurnResult {
            run_id,
            assistant_id,
            wire,
            content,
            tool_calls,
            error,
        } => ai_ctrl::on_ai_turn_result(st, run_id, assistant_id, wire, content, tool_calls, error),
        UiMsg::AiToolOutput {
            run_id,
            call_id,
            event,
        } => ai_ctrl::on_tool_output(st, run_id, &call_id, event),
        UiMsg::AiToolDone {
            run_id,
            assistant_id,
            call,
            result,
        } => ai_ctrl::on_tool_done(st, run_id, assistant_id, call, result),
        UiMsg::AiModelsFetched {
            provider_id,
            result,
        } => modals_ctrl::on_ai_models_fetched(st, &provider_id, result),
        UiMsg::BackupInspectDone { file_path, result } => {
            modals_ctrl::on_backup_inspect_done(st, file_path, result)
        }
        UiMsg::BackupExportDone(result) => modals_ctrl::on_backup_export_done(st, result),
        UiMsg::BackupImportDone(result) => modals_ctrl::on_backup_import_done(st, result),
        UiMsg::UpdateCheckDone {
            nonce,
            silent,
            result,
        } => modals_ctrl::on_update_check_done(st, nonce, silent, result),
        UiMsg::UpdateDownloadProgress { downloaded, total } => {
            modals_ctrl::on_update_download_progress(st, downloaded, total)
        }
        UiMsg::UpdateDownloadDone { info, result } => {
            modals_ctrl::on_update_download_done(st, info, result)
        }
        UiMsg::ChatLoaded { project_id, chat } => {
            if st.active_project_id.as_deref() == Some(project_id.as_str()) {
                let msgs = crate::ai_presets::normalize_chat_messages(&chat.messages);
                let entries = crate::ai_presets::entries_from_messages(&msgs);
                st.messages_by_chat.insert(chat.id.clone(), msgs);
                st.ai_terminal_entries_by_project
                    .insert(project_id.clone(), entries);
                if st.active_chat_id.as_deref() == Some(chat.id.as_str()) {
                    if let Some(app) = st.weak.upgrade() {
                        render::sync_ai_panel(&app, st);
                    }
                }
            }
        }
        UiMsg::ProjectChatsLoaded { project_id, chats } => {
            st.chats_by_project.insert(project_id.clone(), chats);
            if let Some(app) = st.weak.upgrade() {
                render::sync_sidebar(&app, st);
                render::sync_ai_panel(&app, st);
            }
        }
        UiMsg::ShowToast { message, is_error } => st.show_toast(message, is_error),
        UiMsg::ClearToast { nonce } => {
            if st.toast_nonce == nonce {
                if let Some(app) = st.weak.upgrade() {
                    app.set_toast_message("".into());
                }
            }
        }
        UiMsg::ResizePtyIfCurrent {
            session_id,
            terminal_id,
            cols,
            rows,
            nonce,
        } => {
            let still_latest = st
                .tabs
                .iter()
                .find(|t| t.session_id == session_id)
                .and_then(|t| t.terminals.iter().find(|x| x.terminal_id == terminal_id))
                .is_some_and(|x| x.resize_nonce == nonce);
            if still_latest {
                let backend = st.backend.clone();
                st.rt.spawn(async move {
                    let _ = backend
                        .ssh_resize(&session_id, &terminal_id, u32::from(cols), u32::from(rows))
                        .await;
                });
            }
        }
        UiMsg::ClearCopiedRecently { nonce } => {
            if st.clipboard_toast_nonce == nonce {
                st.copied_recently = false;
                if let Some(app) = st.weak.upgrade() {
                    app.set_copied_recently(false);
                }
            }
        }
    }
}
