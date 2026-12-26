use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use slint::ComponentHandle;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::ai_presets::{get_provider_preset, is_local_endpoint};
use crate::error::AppError;
use crate::events::EventSink;
use crate::i18n::{translate_error, tr, trf, Locale, Msg};
use crate::models::{
    AuthType, BackupExportRequest, BackupExportResult, BackupImportRequest, BackupImportResult,
    BackupPreview, CommandScope, ConnectRequest, ForwardKind, PortForwardConfig,
    SaveAiConfigRequest, SaveCustomCommandRequest, SaveProfileRequest, SaveProjectRequest,
    ServerProfile, SessionInfo, StartForwardRequest, TerminalEvent,
};
use crate::terminal::TerminalEmulator;
use crate::ui::render;
use crate::ui::state::{
    AppWindow, BackupMode, ConfirmAction, ConnModalData, ConnModalMode, HostKeyPromptData,
    SessionTabState, TerminalTabState, TextPromptAction, UiMsg, UiState, UpdatePhase,
};
use crate::ui::{sftp_ctrl, terminal_ctrl};
use crate::updater::UpdateReleaseInfo;

fn clone_connect_req(req: &ConnectRequest) -> ConnectRequest {
    ConnectRequest {
        profile_id: req.profile_id.clone(),
        host: req.host.clone(),
        port: req.port,
        username: req.username.clone(),
        auth_type: req.auth_type,
        password: req.password.clone(),
        private_key_path: req.private_key_path.clone(),
        passphrase: req.passphrase.clone(),
        ai_share_account: req.ai_share_account,
        ai_username: req.ai_username.clone(),
        ai_password: req.ai_password.clone(),
        port_forwards: req.port_forwards.clone(),
        trusted_fingerprint: req.trusted_fingerprint.clone(),
        replace_host_key: req.replace_host_key,
        cols: req.cols,
        rows: req.rows,
    }
}

fn parent_of(path: &str) -> String {
    if path.is_empty() || path == "/" {
        return "/".to_string();
    }
    let clean = path.trim_end_matches(['/', '\\']);
    if clean.len() == 2 && clean.as_bytes()[1] == b':' {
        return format!("{clean}\\");
    }
    if let Some(idx) = clean.rfind(['/', '\\']) {
        if idx == 0 {
            return "/".to_string();
        }
        let parent = &clean[..idx];
        if parent.len() == 2 && parent.as_bytes()[1] == b':' {
            return format!("{parent}\\");
        }
        return parent.to_string();
    }
    "/".to_string()
}

fn parse_forward_kind(kind: &str) -> ForwardKind {
    match kind {
        "remote" => ForwardKind::Remote,
        "dynamic" => ForwardKind::Dynamic,
        _ => ForwardKind::Local,
    }
}

fn parse_forward_inputs(
    locale: Locale,
    kind_str: &str,
    bind_host: &str,
    bind_port: &str,
    target_host: &str,
    target_port: &str,
) -> Result<(ForwardKind, String, u16, Option<String>, Option<u16>), String> {
    let kind = parse_forward_kind(kind_str);
    let bh = bind_host.trim().to_string();
    if bh.is_empty() {
        return Err(tr(locale, Msg::ForwardInvalidBind).to_string());
    }
    let bp = bind_port
        .trim()
        .parse::<u16>()
        .map_err(|_| tr(locale, Msg::ForwardInvalidPort).to_string())?;
    if kind == ForwardKind::Dynamic {
        return Ok((kind, bh, bp, None, None));
    }
    let th = target_host.trim().to_string();
    if th.is_empty() {
        return Err(tr(locale, Msg::ForwardInvalidTarget).to_string());
    }
    let tp = target_port
        .trim()
        .parse::<u16>()
        .map_err(|_| tr(locale, Msg::ForwardInvalidPort).to_string())?;
    if tp == 0 {
        return Err(tr(locale, Msg::ForwardInvalidPort).to_string());
    }
    Ok((kind, bh, bp, Some(th), Some(tp)))
}

fn open_modal(app: &AppWindow, st: &mut UiState, name: &str) {
    st.active_modal = Some(name.to_string());
    app.set_active_modal(name.into());
}

fn close_active_modal(app: &AppWindow, st: &mut UiState) {
    if st.active_modal.as_deref() == Some("file-editor") {
        if let Some(ed) = &st.file_editor {
            if ed.saving {
                return;
            }
            if ed.dirty {
                let locale = st.locale();
                let file_name = ed.file_name.clone();
                st.confirm_state = Some(ConfirmAction::DiscardEditorChanges { reload: false });
                app.set_confirm_title(tr(locale, Msg::EditorDiscardTitle).into());
                app.set_confirm_description(
                    trf(locale, Msg::EditorDiscardDescription, &[("name", &file_name)]).into(),
                );
                app.set_confirm_label(tr(locale, Msg::EditorDiscardConfirm).into());
                app.set_confirm_danger(true);
                app.set_confirm_busy(false);
                app.set_active_prompt_kind("confirm".into());
                return;
            }
        }
        st.file_editor = None;
        app.set_editor_content("".into());
        app.set_editor_find_query("".into());
    }
    if st.active_modal.as_deref() == Some("host-key") {
        st.host_key_prompt = None;
        if st.conn_modal.is_some() {
            open_modal(app, st, "connection");
            render::sync_connection_modal(app, st);
            return;
        }
    }
    let was_editor = st.active_modal.as_deref() == Some("file-editor");
    st.active_modal = None;
    st.conn_modal = None;
    st.host_key_prompt = None;
    st.forward_session_id = None;
    st.backup_mode = None;
    st.editing_project_id = None;
    st.editing_command_id = None;
    app.set_active_modal("".into());
    if was_editor && st.active_tab().is_some() {
        app.invoke_focus_terminal_view();
    }
}

fn build_profile_connect_request(
    profile: &ServerProfile,
    cols: u32,
    rows: u32,
    entered_secret: Option<String>,
    trusted_fingerprint: Option<String>,
    replace_host_key: bool,
) -> ConnectRequest {
    let entered = entered_secret.filter(|s| !s.is_empty());
    let (password, passphrase) = match profile.auth_type {
        AuthType::Password => (entered, None),
        AuthType::PrivateKey => (None, entered),
    };
    ConnectRequest {
        profile_id: Some(profile.id.clone()),
        host: profile.host.clone(),
        port: profile.port,
        username: profile.username.clone(),
        auth_type: profile.auth_type,
        password,
        private_key_path: profile.private_key_path.clone(),
        passphrase,
        ai_share_account: profile.ai_share_account,
        ai_username: profile.ai_username.clone(),
        ai_password: None,
        port_forwards: profile.port_forwards.clone(),
        trusted_fingerprint,
        replace_host_key,
        cols,
        rows,
    }
}

#[allow(clippy::too_many_arguments)]
fn launch_connect(
    st: &mut UiState,
    profile_id: Option<String>,
    project_id: Option<String>,
    replace_tab_id: Option<String>,
    title: String,
    is_local: bool,
    profile_forwards: Vec<PortForwardConfig>,
    req: ConnectRequest,
) -> u64 {
    st.next_seq += 1;
    let connect_id = st.next_seq;
    if let Some(pid) = profile_id.as_ref() {
        st.connecting_profiles.insert(pid.clone());
    }
    if let Some(conn) = st.conn_modal.as_mut() {
        conn.active_connect_id = connect_id;
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_workspace(&app, st);
    }

    let (event_sink, rx) = EventSink::channel();
    let rx_holder = Arc::new(Mutex::new(Some(rx)));
    let backend = st.backend.clone();
    let tx = st.ui_tx.clone();
    let req_for_msg = clone_connect_req(&req);
    let sink_for_msg = event_sink.clone();

    st.rt.spawn(async move {
        let res = backend.ssh_connect(req, event_sink).await;
        match res {
            Ok(info) => {
                let _ = tx.send(UiMsg::ConnectSuccess {
                    connect_id,
                    profile_id,
                    project_id,
                    replace_tab_id,
                    req: req_for_msg,
                    info,
                    title,
                    is_local,
                    profile_forwards,
                    event_sink: sink_for_msg,
                    rx: rx_holder,
                });
            }
            Err(err) => {
                let _ = tx.send(UiMsg::ConnectError {
                    connect_id,
                    profile_id,
                    replace_tab_id,
                    target_project_id: project_id,
                    req: req_for_msg,
                    err,
                });
            }
        }
        let _ = slint::invoke_from_event_loop(|| {});
    });

    connect_id
}

fn open_connection_modal_create(app: &AppWindow, st: &mut UiState, mode: ConnModalMode) {
    let ssh_config = Some(st.backend.list_ssh_config_hosts());
    let local_user = crate::models::local_username();
    app.set_conn_name("".into());
    app.set_conn_host("".into());
    app.set_conn_port("22".into());
    app.set_conn_username(
        if matches!(mode, ConnModalMode::Create) {
            "root".into()
        } else {
            local_user.into()
        },
    );
    app.set_conn_auth_type("password".into());
    app.set_conn_private_key_path("".into());
    app.set_conn_secret("".into());
    app.set_conn_save_secret(true);
    app.set_conn_ai_share(true);
    app.set_conn_ai_username("".into());
    app.set_conn_ai_secret("".into());

    st.conn_modal = Some(ConnModalData {
        mode,
        profile_id: None,
        port_forwards: Vec::new(),
        ssh_config,
        skipped_options: Vec::new(),
        busy: false,
        has_existing_secret: false,
        has_existing_ai_secret: false,
        error: None,
        active_connect_id: 0,
    });
    open_modal(app, st, "connection");
    render::sync_connection_modal(app, st);
}

fn open_connection_modal_for_profile(
    app: &AppWindow,
    st: &mut UiState,
    profile: &ServerProfile,
    prompt_only: bool,
    initial_error: Option<Arc<AppError>>,
) {
    let ssh_config = if prompt_only {
        None
    } else {
        Some(st.backend.list_ssh_config_hosts())
    };
    let has_secret = st.backend.has_saved_secret(&profile.id);
    let has_ai_secret = st.backend.has_saved_ai_secret(&profile.id);

    app.set_conn_name(profile.name.clone().into());
    app.set_conn_host(profile.host.clone().into());
    app.set_conn_port(profile.port.to_string().into());
    app.set_conn_username(profile.username.clone().into());
    app.set_conn_auth_type(match profile.auth_type {
        AuthType::Password => "password".into(),
        AuthType::PrivateKey => "private_key".into(),
    });
    app.set_conn_private_key_path(profile.private_key_path.clone().unwrap_or_default().into());
    app.set_conn_secret("".into());
    app.set_conn_save_secret(profile.save_secret);
    app.set_conn_ai_share(profile.ai_share_account);
    app.set_conn_ai_username(profile.ai_username.clone().into());
    app.set_conn_ai_secret("".into());

    let mode = if prompt_only {
        ConnModalMode::PromptSecret {
            profile_id: profile.id.clone(),
            initial_error,
        }
    } else {
        ConnModalMode::Edit {
            profile_id: profile.id.clone(),
        }
    };

    st.conn_modal = Some(ConnModalData {
        mode,
        profile_id: Some(profile.id.clone()),
        port_forwards: profile.port_forwards.clone(),
        ssh_config,
        skipped_options: Vec::new(),
        busy: false,
        has_existing_secret: has_secret,
        has_existing_ai_secret: has_ai_secret,
        error: None,
        active_connect_id: 0,
    });
    open_modal(app, st, "connection");
    render::sync_connection_modal(app, st);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectAttemptOutcome {
    StartedOrSwitched,
    NeedsManualSecret,
}

fn connect_profile_internal(
    st: &mut UiState,
    profile_id: &str,
    replace_tab_id: Option<String>,
    open_prompt_if_needed: bool,
) -> ConnectAttemptOutcome {
    let Some(profile) = st.profiles.iter().find(|p| p.id == profile_id).cloned() else {
        return ConnectAttemptOutcome::StartedOrSwitched;
    };

    if replace_tab_id.is_none() {
        let active_pid = st.active_project_id.as_deref();
        if let Some(existing) = st.tabs.iter().find(|t| {
            t.profile_id.as_deref() == Some(profile_id)
                && (active_pid.is_none() || t.project_id.as_deref() == active_pid)
        }) {
            let tid = existing.tab_id.clone();
            let status = existing.status.clone();
            if status != "disconnected" {
                st.active_tab_id = Some(tid);
                if let Some(app) = st.weak.upgrade() {
                    if st.active_modal.as_deref() == Some("server-library") {
                        close_active_modal(&app, st);
                    }
                    render::sync_workspace(&app, st);
                    render::sync_ai_panel(&app, st);
                    app.invoke_focus_terminal_view();
                }
                return ConnectAttemptOutcome::StartedOrSwitched;
            }
            return connect_profile_internal(st, profile_id, Some(tid), open_prompt_if_needed);
        }
    }

    let has_saved = st.backend.has_saved_secret(&profile.id);
    let can_auto = profile.is_local
        || (profile.save_secret && has_saved)
        || (profile.auth_type == AuthType::PrivateKey && !profile.save_secret);

    if !can_auto {
        if open_prompt_if_needed {
            if let Some(app) = st.weak.upgrade() {
                open_connection_modal_for_profile(&app, st, &profile, true, None);
            }
        }
        return ConnectAttemptOutcome::NeedsManualSecret;
    }

    if let Some(tid) = replace_tab_id.as_ref() {
        st.reconnecting_tab = Some(tid.clone());
    }

    let title = render::display_profile_name(&profile, st.locale());
    let project_id = st.active_project_id.clone();
    let req = build_profile_connect_request(
        &profile,
        u32::from(st.term_cols.max(20)),
        u32::from(st.term_rows.max(5)),
        None,
        None,
        false,
    );
    launch_connect(
        st,
        Some(profile.id.clone()),
        project_id,
        replace_tab_id,
        title,
        profile.is_local,
        profile.port_forwards.clone(),
        req,
    );
    if let Some(app) = st.weak.upgrade() {
        if st.active_modal.as_deref() == Some("server-library") {
            close_active_modal(&app, st);
        }
    }
    ConnectAttemptOutcome::StartedOrSwitched
}

fn switch_active_project(st: &mut UiState, app: &AppWindow, project_id: String) {
    st.active_project_id = Some(project_id.clone());
    st.collapsed_projects.remove(&project_id);

    if !st.chats_by_project.contains_key(&project_id) {
        if let Ok(chats) = st.backend.list_chat_sessions(&project_id) {
            st.chats_by_project.insert(project_id.clone(), chats);
        }
    }

    let next_chat_id = st
        .chats_by_project
        .get(&project_id)
        .and_then(|list| list.first())
        .map(|c| c.id.clone());
    st.active_chat_id = next_chat_id.clone();

    if let Some(cid) = next_chat_id {
        if !st.messages_by_chat.contains_key(&cid) {
            if let Ok(chat) = st.backend.get_chat_session(&cid) {
                let msgs = crate::ai_presets::normalize_chat_messages(&chat.messages);
                let entries = crate::ai_presets::entries_from_messages(&msgs);
                st.messages_by_chat.insert(cid, msgs);
                st.ai_terminal_entries_by_project
                    .insert(project_id.clone(), entries);
            }
        }
    }

    let active_belongs = st.active_tab().is_some_and(|t| {
        t.project_id.is_none() || t.project_id.as_deref() == Some(project_id.as_str())
    });
    if !active_belongs {
        st.active_tab_id = st
            .tabs
            .iter()
            .find(|t| t.project_id.as_deref() == Some(project_id.as_str()))
            .or_else(|| st.tabs.iter().find(|t| t.project_id.is_none()))
            .map(|t| t.tab_id.clone());
    }

    render::sync_sidebar(app, st);
    render::sync_workspace(app, st);
    render::sync_ai_panel(app, st);
}

fn select_chat_internal(st: &mut UiState, app: &AppWindow, project_id: String, chat_id: String) {
    if st.active_project_id.as_deref() != Some(project_id.as_str()) {
        st.active_project_id = Some(project_id.clone());
    }
    st.collapsed_projects.remove(&project_id);
    st.active_chat_id = Some(chat_id.clone());

    if !st.messages_by_chat.contains_key(&chat_id) {
        if let Ok(chat) = st.backend.get_chat_session(&chat_id) {
            let msgs = crate::ai_presets::normalize_chat_messages(&chat.messages);
            let entries = crate::ai_presets::entries_from_messages(&msgs);
            st.messages_by_chat.insert(chat_id, msgs);
            st.ai_terminal_entries_by_project
                .insert(project_id, entries);
        }
    }

    render::sync_sidebar(app, st);
    render::sync_workspace(app, st);
    render::sync_ai_panel(app, st);
}

fn load_ai_provider_fields(app: &AppWindow, st: &UiState, provider_id: &str) {
    let preset = get_provider_preset(provider_id);
    let saved = st
        .ai_config
        .as_ref()
        .and_then(|c| c.providers.iter().find(|p| p.id == preset.id));
    let base_url = saved
        .map(|p| p.base_url.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| preset.base_url.to_string());
    let model = saved
        .map(|p| p.model.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| preset.models.first().map(|m| (*m).to_string()))
        .unwrap_or_default();

    app.set_ai_set_base_url(base_url.into());
    app.set_ai_set_model(model.into());
    app.set_ai_set_api_key("".into());
    app.set_ai_set_show_key(false);
    app.set_ai_set_error("".into());
    app.set_ai_set_saved_hint("".into());
    app.set_ai_set_model_filter("".into());
}

fn reload_all_after_backup_import(st: &mut UiState) {
    st.settings = st.backend.get_settings().unwrap_or_default();
    st.ai_config = st.backend.ai_get_config().ok();
    st.profiles = st.backend.list_profiles().unwrap_or_default();
    st.projects = st.backend.list_projects().unwrap_or_default();
    st.custom_commands = st.backend.list_custom_commands().unwrap_or_default();
    st.known_hosts = st.backend.list_known_hosts().unwrap_or_default();
    for p in &st.projects {
        if let Ok(list) = st.backend.list_chat_sessions(&p.id) {
            st.chats_by_project.insert(p.id.clone(), list);
        }
    }
    if st
        .active_project_id
        .as_ref()
        .is_some_and(|id| !st.projects.iter().any(|p| &p.id == id))
    {
        st.active_project_id = st.projects.first().map(|p| p.id.clone());
    }
}

fn open_backup_import_picker(st: &UiState) {
    let title = tr(st.locale(), Msg::BackupDialogImportTitle).to_string();
    let backend = st.backend.clone();
    let tx = st.ui_tx.clone();
    st.rt.spawn(async move {
        let picked = rfd::AsyncFileDialog::new()
            .set_title(&title)
            .add_filter("FlintSSH Backup", &["json", "flintssh", "fluxssh"])
            .pick_file()
            .await;
        let Some(file) = picked else {
            return;
        };
        let path = file.path().to_string_lossy().to_string();
        let result = backend.inspect_backup(path.clone()).await;
        let _ = tx.send(UiMsg::BackupInspectDone {
            file_path: path,
            result,
        });
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn refresh_port_forwards(st: &mut UiState, session_id: String) {
    let backend = st.backend.clone();
    let tx = st.ui_tx.clone();
    st.rt.spawn(async move {
        let list = backend.list_port_forwards(&session_id).await;
        let _ = tx.send(UiMsg::ForwardsListed { session_id, list });
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn spawn_update_check(st: &mut UiState, silent: bool, delay: std::time::Duration) {
    if matches!(
        st.update.phase,
        UpdatePhase::Checking | UpdatePhase::Downloading { .. } | UpdatePhase::ReadyToRestart { .. }
    ) {
        return;
    }
    st.update.check_nonce += 1;
    let nonce = st.update.check_nonce;
    st.update.error = None;
    if !silent {
        st.update.phase = UpdatePhase::Checking;
        if let Some(app) = st.weak.upgrade() {
            render::sync_update_ui(&app, st);
        }
    }

    let tx = st.ui_tx.clone();
    st.rt.spawn(async move {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let result = crate::updater::check_latest_release().await;
        let _ = tx.send(UiMsg::UpdateCheckDone {
            nonce,
            silent,
            result,
        });
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn on_update_check_done(
    st: &mut UiState,
    nonce: u64,
    silent: bool,
    result: Result<Option<UpdateReleaseInfo>, AppError>,
) {
    if st.update.check_nonce != nonce {
        return;
    }
    if matches!(
        st.update.phase,
        UpdatePhase::Downloading { .. } | UpdatePhase::ReadyToRestart { .. }
    ) {
        return;
    }

    let locale = st.locale();
    match result {
        Ok(Some(info)) => {
            st.update.error = None;
            st.update.phase = UpdatePhase::Available(info);
            if let Some(app) = st.weak.upgrade() {
                render::sync_update_ui(&app, st);
                // When user explicitly clicked "Check for updates", open UpdateModal directly
                if !silent {
                    open_modal(&app, st, "update");
                }
            }
        }
        Ok(None) => {
            st.update.error = None;
            st.update.phase = if silent {
                UpdatePhase::Idle
            } else {
                UpdatePhase::UpToDate
            };
            if let Some(app) = st.weak.upgrade() {
                render::sync_update_ui(&app, st);
            }
        }
        Err(err) => {
            if silent {
                st.update.phase = UpdatePhase::Idle;
            } else {
                let msg = translate_error(locale, &err);
                st.update.phase = UpdatePhase::Idle;
                st.update.error = Some(msg.clone());
                st.show_toast(msg, true);
            }
            if let Some(app) = st.weak.upgrade() {
                render::sync_update_ui(&app, st);
            }
        }
    }
}

pub fn on_update_download_progress(st: &mut UiState, downloaded: u64, total: u64) {
    if let UpdatePhase::Downloading {
        downloaded: dl_ref,
        total: tot_ref,
        ..
    } = &mut st.update.phase
    {
        *dl_ref = downloaded;
        *tot_ref = total;
        if let Some(app) = st.weak.upgrade() {
            render::sync_update_ui(&app, st);
        }
    }
}

pub fn on_update_download_done(
    st: &mut UiState,
    info: UpdateReleaseInfo,
    result: Result<std::path::PathBuf, AppError>,
) {
    let locale = st.locale();
    match result {
        Ok(staged_path) => {
            if st.active_modal.as_deref() == Some("update") {
                match crate::updater::apply_staged_update_and_restart(&staged_path) {
                    Ok(()) => {
                        st.update.error = None;
                        st.update.phase = UpdatePhase::ReadyToRestart { info, staged_path };
                        let _ = slint::quit_event_loop();
                        return;
                    }
                    Err(err) => {
                        let msg = translate_error(locale, &err);
                        st.update.error = Some(msg.clone());
                        st.update.phase = UpdatePhase::ReadyToRestart { info, staged_path };
                        if let Some(app) = st.weak.upgrade() {
                            render::sync_update_ui(&app, st);
                        }
                        st.show_toast(msg, true);
                        return;
                    }
                }
            }

            let version = info.version.clone();
            st.update.error = None;
            st.update.phase = UpdatePhase::ReadyToRestart { info, staged_path };
            if let Some(app) = st.weak.upgrade() {
                render::sync_update_ui(&app, st);
                let toast = trf(locale, Msg::UpdateReadyToast, &[("version", &version)]);
                st.show_toast(toast, false);
            }
        }
        Err(AppError::TransferCancelled) => {
            st.update.error = None;
            st.update.phase = UpdatePhase::Available(info);
            if let Some(app) = st.weak.upgrade() {
                render::sync_update_ui(&app, st);
            }
        }
        Err(err) => {
            let msg = translate_error(locale, &err);
            st.update.error = Some(msg.clone());
            st.update.phase = UpdatePhase::Available(info);
            if let Some(app) = st.weak.upgrade() {
                render::sync_update_ui(&app, st);
            }
            st.show_toast(msg, true);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn on_connect_success(
    st: &mut UiState,
    connect_id: u64,
    profile_id: Option<String>,
    project_id: Option<String>,
    replace_tab_id: Option<String>,
    req: ConnectRequest,
    info: SessionInfo,
    title: String,
    is_local: bool,
    _profile_forwards: Vec<PortForwardConfig>,
    _event_sink: EventSink<TerminalEvent>,
    rx: Arc<Mutex<Option<mpsc::UnboundedReceiver<TerminalEvent>>>>,
) {
    if let Some(pid) = profile_id.as_ref() {
        st.connecting_profiles.remove(pid);
    }
    if st.connecting_profiles.is_empty() {
        st.connecting_all = false;
    }
    if let Some(rtid) = replace_tab_id.as_ref() {
        if st.reconnecting_tab.as_deref() == Some(rtid.as_str()) {
            st.reconnecting_tab = None;
        }
    }

    if req.trusted_fingerprint.is_some() {
        st.known_hosts = st.backend.list_known_hosts().unwrap_or_default();
        st.host_key_prompt = None;
    }

    if let Some(app) = st.weak.upgrade() {
        let close_conn = st
            .conn_modal
            .as_ref()
            .is_some_and(|c| c.active_connect_id == connect_id);
        if close_conn || st.active_modal.as_deref() == Some("host-key") {
            st.conn_modal = None;
            st.host_key_prompt = None;
            close_active_modal(&app, st);
        }
        render::sync_known_hosts(&app, st);
    }

    let home_dir = if info.home_dir.is_empty() {
        "/".to_string()
    } else {
        info.home_dir.clone()
    };

    let init_cols = u16::try_from(req.cols.max(20)).unwrap_or(80);
    let init_rows = u16::try_from(req.rows.max(5)).unwrap_or(24);
    let term_state = TerminalTabState {
        terminal_id: info.terminal_id.clone(),
        title: None,
        seq: 1,
        status: "connected".to_string(),
        emu: TerminalEmulator::new(init_cols, init_rows),
        server_commands: None,
        server_commands_loading: false,
        palette: None,
        resize_nonce: 0,
    };

    if let Some(rx_stream) = rx.lock().ok().and_then(|mut g| g.take()) {
        terminal_ctrl::spawn_terminal_reader(
            st,
            info.session_id.clone(),
            info.terminal_id.clone(),
            rx_stream,
        );
    }

    let target_tab_id = if let Some(existing_tid) = replace_tab_id
        .as_ref()
        .filter(|tid| st.tabs.iter().any(|t| &t.tab_id == *tid))
    {
        let tid = existing_tid.clone();
        if let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tid) {
            tab.session_id = info.session_id.clone();
            tab.home_dir = home_dir.clone();
            tab.current_path = home_dir.clone();
            tab.status = "connected".to_string();
            tab.is_local = is_local;
            tab.sftp_available = info.sftp_available;
            tab.ai_account = info.ai_account.clone();
            tab.ai_shared = info.ai_shared;
            tab.terminals = vec![term_state];
            tab.active_terminal_id = info.terminal_id.clone();
            tab.sftp_tree = Default::default();
            tab.sftp_entries.clear();
            tab.sftp_loading = false;
            tab.sftp_error = None;
        }
        tid
    } else {
        let tid = Uuid::new_v4().to_string();
        st.tabs.push(SessionTabState {
            tab_id: tid.clone(),
            session_id: info.session_id.clone(),
            profile_id,
            project_id,
            title,
            host: req.host.clone(),
            port: req.port,
            username: req.username.clone(),
            home_dir: home_dir.clone(),
            current_path: home_dir.clone(),
            status: "connected".to_string(),
            is_local,
            sftp_available: info.sftp_available,
            ai_account: info.ai_account.clone(),
            ai_shared: info.ai_shared,
            terminals: vec![term_state],
            active_terminal_id: info.terminal_id.clone(),
            sftp_tree: Default::default(),
            sftp_entries: Vec::new(),
            sftp_loading: false,
            sftp_error: None,
            sftp_show_tree: true,
            sftp_show_hidden: false,
        });
        tid
    };

    st.active_tab_id = Some(target_tab_id);

    if info.sftp_available {
        sftp_ctrl::load_sftp_dir(st, info.session_id.clone(), home_dir.clone());
        sftp_ctrl::fetch_tree_folder(st, info.session_id.clone(), home_dir, false);
    }

    if !info.forward_warnings.is_empty() {
        st.show_toast(info.forward_warnings.join(" | "), true);
    } else if let Some(warn) = info.ai_warning {
        st.show_toast(warn, true);
    }

    if let Some(app) = st.weak.upgrade() {
        render::sync_sidebar(&app, st);
        render::sync_workspace(&app, st);
        render::sync_ai_panel(&app, st);
        app.invoke_focus_terminal_view();
    }
}

pub fn on_connect_error(
    st: &mut UiState,
    connect_id: u64,
    profile_id: Option<String>,
    replace_tab_id: Option<String>,
    target_project_id: Option<String>,
    req: ConnectRequest,
    err: AppError,
) {
    if let Some(pid) = profile_id.as_ref() {
        st.connecting_profiles.remove(pid);
    }
    if st.connecting_profiles.is_empty() {
        st.connecting_all = false;
    }
    if let Some(rtid) = replace_tab_id.as_ref() {
        if st.reconnecting_tab.as_deref() == Some(rtid.as_str()) {
            st.reconnecting_tab = None;
        }
    }

    let locale = st.locale();
    if let Some(conn) = st.conn_modal.as_mut() {
        if conn.active_connect_id == connect_id {
            conn.busy = false;
        }
    }

    match err {
        AppError::HostKeyUntrusted {
            host,
            port,
            key_type,
            fingerprint,
            known_key_types,
        } => {
            st.host_key_prompt = Some(HostKeyPromptData {
                is_changed: false,
                host,
                port,
                key_type,
                expected_fingerprint: None,
                fingerprint,
                known_algorithms: known_key_types,
                req,
                pending_profile_id: profile_id,
                target_tab_id: replace_tab_id,
                target_project_id,
                busy: false,
            });
            if let Some(app) = st.weak.upgrade() {
                open_modal(&app, st, "host-key");
                render::sync_host_key_modal(&app, st);
                render::sync_workspace(&app, st);
            }
        }
        AppError::HostKeyChanged {
            host,
            port,
            key_type,
            expected_fingerprint,
            actual_fingerprint,
        } => {
            st.host_key_prompt = Some(HostKeyPromptData {
                is_changed: true,
                host,
                port,
                key_type,
                expected_fingerprint: Some(expected_fingerprint),
                fingerprint: actual_fingerprint,
                known_algorithms: Vec::new(),
                req,
                pending_profile_id: profile_id,
                target_tab_id: replace_tab_id,
                target_project_id,
                busy: false,
            });
            if let Some(app) = st.weak.upgrade() {
                open_modal(&app, st, "host-key");
                render::sync_host_key_modal(&app, st);
                render::sync_workspace(&app, st);
            }
        }
        other => {
            if st.active_modal.as_deref() == Some("host-key") {
                st.host_key_prompt = None;
                if let Some(app) = st.weak.upgrade() {
                    close_active_modal(&app, st);
                }
            }

            let is_conn_modal_attempt = st.active_modal.as_deref() == Some("connection")
                && st
                    .conn_modal
                    .as_ref()
                    .is_some_and(|c| c.active_connect_id == connect_id);

            if is_conn_modal_attempt {
                let translated = translate_error(locale, &other);
                if let Some(conn) = st.conn_modal.as_mut() {
                    conn.busy = false;
                    conn.error = Some(translated);
                }
                if let Some(app) = st.weak.upgrade() {
                    render::sync_connection_modal(&app, st);
                    render::sync_workspace(&app, st);
                }
                return;
            }

            if matches!(other, AppError::AuthFailed(_)) {
                if let Some(pid) = profile_id {
                    if let Some(profile) = st.profiles.iter().find(|p| p.id == pid).cloned() {
                        if let Some(app) = st.weak.upgrade() {
                            open_connection_modal_for_profile(
                                &app,
                                st,
                                &profile,
                                true,
                                Some(Arc::new(other)),
                            );
                            render::sync_workspace(&app, st);
                        }
                        return;
                    }
                }
            }

            st.show_toast(translate_error(locale, &other), true);
            if let Some(app) = st.weak.upgrade() {
                render::sync_workspace(&app, st);
            }
        }
    }
}

pub fn on_ai_models_fetched(
    st: &mut UiState,
    provider_id: &str,
    result: Result<Vec<String>, AppError>,
) {
    let locale = st.locale();
    let Some(app) = st.weak.upgrade() else {
        return;
    };
    app.set_ai_set_fetching(false);
    if st.ai_set_selected_provider != provider_id {
        return;
    }
    match result {
        Ok(models) => {
            if app.get_ai_set_model().trim().is_empty() {
                if let Some(first) = models.first() {
                    app.set_ai_set_model(first.clone().into());
                }
            }
            st.ai_set_fetched_models = models;
            app.set_ai_set_error("".into());
            render::sync_ai_settings_tab(&app, st);
        }
        Err(err) => {
            app.set_ai_set_error(translate_error(locale, &err).into());
        }
    }
}

pub fn on_backup_inspect_done(
    st: &mut UiState,
    file_path: String,
    result: Result<BackupPreview, AppError>,
) {
    let locale = st.locale();
    let Some(app) = st.weak.upgrade() else {
        return;
    };
    match result {
        Ok(preview) => {
            st.backup_mode = Some(BackupMode::Import { file_path, preview });
            app.set_backup_error("".into());
            app.set_backup_busy(false);
            app.set_backup_passphrase("".into());
            app.set_backup_confirm_passphrase("".into());
            app.set_backup_skip_secrets(false);
            app.set_backup_overwrite_settings(false);
            open_modal(&app, st, "backup");
            render::sync_backup_modal(&app, st);
        }
        Err(err) => {
            st.show_toast(translate_error(locale, &err), true);
        }
    }
}

pub fn on_backup_export_done(st: &mut UiState, result: Result<BackupExportResult, AppError>) {
    let locale = st.locale();
    let Some(app) = st.weak.upgrade() else {
        return;
    };
    app.set_backup_busy(false);
    match result {
        Ok(res) => {
            close_active_modal(&app, st);
            let mut msg = trf(
                locale,
                Msg::BackupExportSuccess,
                &[
                    ("servers", &res.profile_count.to_string()),
                    ("projects", &res.project_count.to_string()),
                    ("commands", &res.command_count.to_string()),
                    ("hosts", &res.known_host_count.to_string()),
                ],
            );
            if res.secret_count > 0 {
                msg.push_str(&trf(
                    locale,
                    Msg::BackupExportSuccessSecrets,
                    &[("count", &res.secret_count.to_string())],
                ));
            }
            st.show_toast(msg, false);
        }
        Err(err) => {
            app.set_backup_error(translate_error(locale, &err).into());
        }
    }
}

pub fn on_backup_import_done(st: &mut UiState, result: Result<BackupImportResult, AppError>) {
    let locale = st.locale();
    let Some(app) = st.weak.upgrade() else {
        return;
    };
    app.set_backup_busy(false);
    match result {
        Ok(res) => {
            reload_all_after_backup_import(st);
            close_active_modal(&app, st);
            render::sync_all(&app, st);
            let mut msg = trf(
                locale,
                Msg::BackupImportSuccess,
                &[
                    ("servers", &res.servers_added.to_string()),
                    ("projects", &res.projects_added.to_string()),
                    ("commands", &res.commands_added.to_string()),
                    ("hosts", &res.known_hosts_added.to_string()),
                ],
            );
            if res.secrets_imported > 0 {
                msg.push_str(&trf(
                    locale,
                    Msg::BackupImportSuccessSecrets,
                    &[("count", &res.secrets_imported.to_string())],
                ));
            }
            st.show_toast(msg, false);
        }
        Err(err) => {
            app.set_backup_error(translate_error(locale, &err).into());
        }
    }
}

pub fn bind(app: &AppWindow, state: &Rc<RefCell<UiState>>) {
    // Sidebar / TopBar / Workspace navigation
    {
        let weak = app.as_weak();
        app.on_toggle_sidebar(move || {
            if let Some(app) = weak.upgrade() {
                app.set_sidebar_open(!app.get_sidebar_open());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_toggle_ai_collapsed(move || {
            let s = st.borrow();
            if s.active_project_id.is_none() {
                return;
            }
            if let Some(app) = weak.upgrade() {
                app.set_ai_collapsed(!app.get_ai_collapsed());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_toggle_sftp(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let Some(tab) = s.active_tab() else {
                return;
            };
            if tab.status == "disconnected" {
                return;
            }
            if !tab.sftp_available {
                st_show_error_toast(&mut s, Msg::FilesUnavailable);
                return;
            }
            let next = !app.get_sftp_visible();
            app.set_sftp_visible(next);
            if next && tab.sftp_entries.is_empty() && !tab.sftp_loading {
                let sid = tab.session_id.clone();
                let path = if tab.current_path.is_empty() {
                    tab.home_dir.clone()
                } else {
                    tab.current_path.clone()
                };
                sftp_ctrl::load_sftp_dir(&mut s, sid, path);
            }
        });
    }

    // Quick search
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_open_quick_search(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            if s.active_modal.as_deref() == Some("quick-search") {
                close_active_modal(&app, &mut s);
                return;
            }
            s.qs_selected_index = 0;
            app.set_qs_query("".into());
            open_modal(&app, &mut s, "quick-search");
            render::sync_quick_search_modal(&app, &mut s);
            app.invoke_focus_quick_search();
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_qs_query_changed(move |q| {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            app.set_qs_query(q);
            s.qs_selected_index = 0;
            render::sync_quick_search_modal(&app, &mut s);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_qs_move_selection(move |delta| {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let len = s.qs_results.len();
            if len == 0 {
                return;
            }
            let cur = s.qs_selected_index as isize;
            let next = (cur + delta as isize).rem_euclid(len as isize) as usize;
            s.qs_selected_index = next;
            render::sync_quick_search_modal(&app, &mut s);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_qs_accept(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let idx = s.qs_selected_index;
            activate_quick_search_item(&app, &mut s, idx);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_qs_select_item(move |idx| {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            if idx >= 0 {
                activate_quick_search_item(&app, &mut s, idx as usize);
            }
        });
    }

    // Settings modal
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_open_settings(move |tab| {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            app.set_settings_tab(tab.clamp(0, 3));
            let active_pid = s
                .ai_config
                .as_ref()
                .map(|c| {
                    if c.active_provider.is_empty() {
                        crate::ai_presets::detect_provider(&c.base_url).to_string()
                    } else {
                        c.active_provider.clone()
                    }
                })
                .unwrap_or_else(|| "deepseek".to_string());
            s.ai_set_selected_provider = active_pid.clone();
            s.ai_set_fetched_models = s
                .ai_config
                .as_ref()
                .and_then(|c| c.providers.iter().find(|p| p.id == active_pid))
                .map(|p| p.models.clone())
                .unwrap_or_default();
            load_ai_provider_fields(&app, &s, &active_pid);
            open_modal(&app, &mut s, "settings");
            render::sync_settings_preview(&app, &s);
            render::sync_ai_settings_tab(&app, &s);
            render::sync_known_hosts(&app, &s);
        });
    }

    // Server Library & Connection Modals
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_open_server_library(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            open_modal(&app, &mut s, "server-library");
            render::sync_server_library_modal(&app, &s);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_lib_search_changed(move |q| {
            let s = st.borrow();
            if let Some(app) = weak.upgrade() {
                app.set_library_search(q);
                render::sync_server_library_modal(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_open_quick_connect(move || {
            let mut s = st.borrow_mut();
            if let Some(app) = weak.upgrade() {
                open_connection_modal_create(&app, &mut s, ConnModalMode::Quick);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_open_new_profile(move || {
            let mut s = st.borrow_mut();
            if let Some(app) = weak.upgrade() {
                open_connection_modal_create(&app, &mut s, ConnModalMode::Create);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_lib_edit_server(move |id| {
            let mut s = st.borrow_mut();
            let Some(profile) = s.profiles.iter().find(|p| p.id == id.as_str()).cloned() else {
                return;
            };
            if profile.is_local {
                return;
            }
            if let Some(app) = weak.upgrade() {
                open_connection_modal_for_profile(&app, &mut s, &profile, false, None);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_lib_delete_server(move |id| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(profile) = s.profiles.iter().find(|p| p.id == id.as_str()).cloned() else {
                return;
            };
            if profile.is_local {
                return;
            }
            let name = profile.name.clone();
            let host = profile.host.clone();
            s.confirm_state = Some(ConfirmAction::DeleteProfile(profile));
            if let Some(app) = weak.upgrade() {
                app.set_confirm_title(tr(locale, Msg::ProfileDeleteTitle).into());
                app.set_confirm_description(
                    trf(
                        locale,
                        Msg::ProfileDeleteDescription,
                        &[("name", &name), ("host", &host)],
                    )
                    .into(),
                );
                app.set_confirm_label(tr(locale, Msg::CommonDelete).into());
                app.set_confirm_danger(true);
                app.set_confirm_busy(false);
                app.set_active_prompt_kind("confirm".into());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_lib_open_known_hosts(move || {
            let mut s = st.borrow_mut();
            s.known_hosts = s.backend.list_known_hosts().unwrap_or_default();
            if let Some(app) = weak.upgrade() {
                open_modal(&app, &mut s, "known-hosts");
                render::sync_known_hosts(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_lib_open_export(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            s.backup_mode = Some(BackupMode::Export);
            app.set_backup_error("".into());
            app.set_backup_busy(false);
            app.set_backup_include_secrets(false);
            app.set_backup_passphrase("".into());
            app.set_backup_confirm_passphrase("".into());
            app.set_backup_show_passphrase(false);
            open_modal(&app, &mut s, "backup");
            render::sync_backup_modal(&app, &s);
        });
    }
    {
        let st = state.clone();
        app.on_lib_open_import(move || {
            let s = st.borrow();
            open_backup_import_picker(&s);
        });
    }

    // ConnectionModal form actions
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_conn_apply_ssh_config(move |alias| {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let host = s
                .conn_modal
                .as_ref()
                .and_then(|c| c.ssh_config.as_ref())
                .and_then(|cfg| cfg.hosts.iter().find(|h| h.alias == alias.as_str()))
                .cloned();
            let Some(host) = host else {
                return;
            };
            if app.get_conn_name().trim().is_empty() {
                app.set_conn_name(host.alias.into());
            }
            app.set_conn_host(host.host_name.into());
            app.set_conn_port(host.port.to_string().into());
            if !host.user.is_empty() {
                app.set_conn_username(host.user.into());
            }
            if let Some(first_key) = host.identity_files.first() {
                app.set_conn_auth_type("private_key".into());
                app.set_conn_private_key_path(first_key.clone().into());
            }
            if let Some(conn) = s.conn_modal.as_mut() {
                conn.skipped_options = host.skipped;
            }
            render::sync_connection_modal(&app, &s);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_conn_browse_key(move || {
            let s = st.borrow();
            let title = tr(s.locale(), Msg::ConnectPickKeyTitle).to_string();
            let weak_2 = weak.clone();
            s.rt.spawn(async move {
                let picked = rfd::AsyncFileDialog::new().set_title(&title).pick_file().await;
                if let Some(file) = picked {
                    let path = file.path().to_string_lossy().to_string();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = weak_2.upgrade() {
                            app.set_conn_private_key_path(path.into());
                        }
                    });
                }
            });
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_conn_add_forward(move |kind, bh, bp, th, tp| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            match parse_forward_inputs(
                locale,
                kind.as_str(),
                bh.as_str(),
                bp.as_str(),
                th.as_str(),
                tp.as_str(),
            ) {
                Ok((k, bind_host, bind_port, target_host, target_port)) => {
                    if let Some(conn) = s.conn_modal.as_mut() {
                        conn.port_forwards.push(PortForwardConfig {
                            id: Uuid::new_v4().to_string(),
                            kind: k,
                            bind_host,
                            bind_port,
                            target_host,
                            target_port,
                        });
                        conn.error = None;
                    }
                }
                Err(msg) => {
                    if let Some(conn) = s.conn_modal.as_mut() {
                        conn.error = Some(msg);
                    }
                }
            }
            render::sync_connection_modal(&app, &s);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_conn_update_forward(move |id, kind, bh, bp, th, tp| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            match parse_forward_inputs(
                locale,
                kind.as_str(),
                bh.as_str(),
                bp.as_str(),
                th.as_str(),
                tp.as_str(),
            ) {
                Ok((k, bind_host, bind_port, target_host, target_port)) => {
                    if let Some(conn) = s.conn_modal.as_mut() {
                        if let Some(rule) = conn.port_forwards.iter_mut().find(|r| r.id == id.as_str()) {
                            rule.kind = k;
                            rule.bind_host = bind_host;
                            rule.bind_port = bind_port;
                            rule.target_host = target_host;
                            rule.target_port = target_port;
                        }
                        conn.error = None;
                    }
                }
                Err(msg) => {
                    if let Some(conn) = s.conn_modal.as_mut() {
                        conn.error = Some(msg);
                    }
                }
            }
            render::sync_connection_modal(&app, &s);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_conn_delete_forward(move |id| {
            let mut s = st.borrow_mut();
            if let Some(conn) = s.conn_modal.as_mut() {
                conn.port_forwards.retain(|r| r.id != id.as_str());
                conn.error = None;
            }
            if let Some(app) = weak.upgrade() {
                render::sync_connection_modal(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_conn_submit(move |also_connect| {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            handle_conn_submit(&app, &mut s, also_connect);
        });
    }

    // Profile / Session connections
    {
        let st = state.clone();
        app.on_connect_profile(move |id| {
            let mut s = st.borrow_mut();
            connect_profile_internal(&mut s, id.as_str(), None, true);
        });
    }
    {
        let st = state.clone();
        app.on_connect_all_project(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(pid) = s.active_project_id.clone() else {
                return;
            };
            let Some(project) = s.projects.iter().find(|p| p.id == pid).cloned() else {
                return;
            };
            if project.server_ids.is_empty() {
                s.show_toast(tr(locale, Msg::ProjectServersEmpty).to_string(), true);
                return;
            }
            s.connecting_all = true;
            let mut failed_names = Vec::new();
            for sid in &project.server_ids {
                if let ConnectAttemptOutcome::NeedsManualSecret =
                    connect_profile_internal(&mut s, sid, None, false)
                {
                    if let Some(p) = s.profiles.iter().find(|p| &p.id == sid) {
                        failed_names.push(render::display_profile_name(p, locale));
                    }
                }
            }
            if s.connecting_profiles.is_empty() {
                s.connecting_all = false;
            }
            if !failed_names.is_empty() {
                s.show_toast(
                    trf(
                        locale,
                        Msg::ProjectConnectFailed,
                        &[("names", &failed_names.join(", "))],
                    ),
                    true,
                );
            }
            if let Some(app) = s.weak.upgrade() {
                render::sync_workspace(&app, &mut s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_select_session_tab(move |tid| {
            let mut s = st.borrow_mut();
            let tid = tid.to_string();
            if s.tabs.iter().any(|t| t.tab_id == tid) {
                s.active_tab_id = Some(tid);
                if let Some(app) = weak.upgrade() {
                    render::sync_workspace(&app, &mut s);
                    render::sync_ai_panel(&app, &s);
                    app.invoke_focus_terminal_view();
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_close_session_tab(move |tid| {
            let mut s = st.borrow_mut();
            let tid = tid.to_string();
            let Some(pos) = s.tabs.iter().position(|t| t.tab_id == tid) else {
                return;
            };
            let removed = s.tabs.remove(pos);
            let sid = removed.session_id;
            let backend = s.backend.clone();
            s.rt.spawn(async move {
                let _ = backend.ssh_disconnect(&sid).await;
            });

            if s.active_tab_id.as_deref() == Some(tid.as_str()) {
                let active_pid = s.active_project_id.as_deref();
                s.active_tab_id = s
                    .tabs
                    .iter()
                    .find(|t| {
                        active_pid.is_none()
                            || t.project_id.is_none()
                            || t.project_id.as_deref() == active_pid
                    })
                    .map(|t| t.tab_id.clone());
            }

            if let Some(app) = weak.upgrade() {
                render::sync_sidebar(&app, &s);
                render::sync_workspace(&app, &mut s);
                render::sync_ai_panel(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        app.on_reconnect_active(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some((tab_id, profile_id)) = s
                .active_tab()
                .map(|t| (t.tab_id.clone(), t.profile_id.clone()))
            else {
                return;
            };
            let Some(pid) = profile_id else {
                s.show_toast(tr(locale, Msg::TerminalReconnectNoProfile), true);
                return;
            };
            connect_profile_internal(&mut s, &pid, Some(tab_id), true);
        });
    }

    // Projects & Chats
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_new_project(move || {
            let mut s = st.borrow_mut();
            s.editing_project_id = None;
            s.proj_selected_servers.clear();
            if let Some(app) = weak.upgrade() {
                app.set_proj_modal_name("".into());
                app.set_proj_modal_error("".into());
                app.set_proj_modal_saving(false);
                render::sync_project_modal(&app, &s);
                open_modal(&app, &mut s, "project");
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_edit_project(move |id| {
            let mut s = st.borrow_mut();
            let Some(proj) = s.projects.iter().find(|p| p.id == id.as_str()).cloned() else {
                return;
            };
            s.editing_project_id = Some(proj.id.clone());
            s.proj_selected_servers = proj.server_ids.into_iter().collect();
            if let Some(app) = weak.upgrade() {
                app.set_proj_modal_name(proj.name.into());
                app.set_proj_modal_error("".into());
                app.set_proj_modal_saving(false);
                render::sync_project_modal(&app, &s);
                open_modal(&app, &mut s, "project");
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_proj_toggle_server(move |id| {
            let mut s = st.borrow_mut();
            let id = id.to_string();
            if s.proj_selected_servers.contains(&id) {
                s.proj_selected_servers.remove(&id);
            } else {
                s.proj_selected_servers.insert(id);
            }
            if let Some(app) = weak.upgrade() {
                render::sync_project_modal(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_proj_select_all(move || {
            let mut s = st.borrow_mut();
            s.proj_selected_servers = s.profiles.iter().map(|p| p.id.clone()).collect();
            if let Some(app) = weak.upgrade() {
                render::sync_project_modal(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_proj_clear_all(move || {
            let mut s = st.borrow_mut();
            s.proj_selected_servers.clear();
            if let Some(app) = weak.upgrade() {
                render::sync_project_modal(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_proj_save(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let name = app.get_proj_modal_name().to_string();
            let server_ids: Vec<String> = s
                .profiles
                .iter()
                .filter(|p| s.proj_selected_servers.contains(&p.id))
                .map(|p| p.id.clone())
                .collect();
            let editing_id = s.editing_project_id.clone();
            let prev_ids: HashSet<String> = s.projects.iter().map(|p| p.id.clone()).collect();
            match s.backend.save_project(SaveProjectRequest {
                id: editing_id.clone(),
                name,
                server_ids,
            }) {
                Ok(projects) => {
                    s.projects = projects;
                    let created_id = if editing_id.is_none() {
                        s.projects
                            .iter()
                            .find(|p| !prev_ids.contains(&p.id))
                            .map(|p| p.id.clone())
                    } else {
                        None
                    };
                    close_active_modal(&app, &mut s);
                    if let Some(nid) = created_id {
                        switch_active_project(&mut s, &app, nid);
                    } else {
                        render::sync_sidebar(&app, &s);
                        render::sync_workspace(&app, &mut s);
                        render::sync_ai_panel(&app, &s);
                    }
                }
                Err(err) => {
                    app.set_proj_modal_error(translate_error(locale, &err).into());
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_select_project(move |id| {
            let mut s = st.borrow_mut();
            let id = id.to_string();
            let Some(app) = weak.upgrade() else {
                return;
            };
            if s.active_project_id.as_deref() == Some(id.as_str()) {
                if s.collapsed_projects.contains(&id) {
                    s.collapsed_projects.remove(&id);
                } else {
                    s.collapsed_projects.insert(id);
                }
                render::sync_sidebar(&app, &s);
            } else {
                switch_active_project(&mut s, &app, id);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_delete_project(move |id| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(proj) = s.projects.iter().find(|p| p.id == id.as_str()).cloned() else {
                return;
            };
            let name = proj.name.clone();
            s.confirm_state = Some(ConfirmAction::DeleteProject(proj));
            if let Some(app) = weak.upgrade() {
                app.set_confirm_title(tr(locale, Msg::ProjectDeleteTitle).into());
                app.set_confirm_description(
                    trf(locale, Msg::ProjectDeleteDescription, &[("name", &name)]).into(),
                );
                app.set_confirm_label(tr(locale, Msg::CommonDelete).into());
                app.set_confirm_danger(true);
                app.set_confirm_busy(false);
                app.set_active_prompt_kind("confirm".into());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_new_chat(move |project_id| {
            let mut s = st.borrow_mut();
            let pid = if project_id.is_empty() {
                let Some(active) = s.active_project_id.clone() else {
                    return;
                };
                active
            } else {
                project_id.to_string()
            };
            s.active_project_id = Some(pid.clone());
            s.collapsed_projects.remove(&pid);
            let chat_id = Uuid::new_v4().to_string();
            s.active_chat_id = Some(chat_id.clone());
            s.messages_by_chat.insert(chat_id, Vec::new());
            if let Some(app) = weak.upgrade() {
                render::sync_sidebar(&app, &s);
                render::sync_workspace(&app, &mut s);
                render::sync_ai_panel(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_select_chat(move |project_id, chat_id| {
            let mut s = st.borrow_mut();
            if let Some(app) = weak.upgrade() {
                select_chat_internal(&mut s, &app, project_id.to_string(), chat_id.to_string());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_delete_chat(move |project_id, chat_id| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let title = s
                .chats_by_project
                .get(project_id.as_str())
                .and_then(|list| list.iter().find(|c| c.id == chat_id.as_str()))
                .map(|c| c.title.clone())
                .unwrap_or_default();
            s.confirm_state = Some(ConfirmAction::DeleteChat {
                project_id: project_id.to_string(),
                chat_id: chat_id.to_string(),
            });
            if let Some(app) = weak.upgrade() {
                app.set_confirm_title(tr(locale, Msg::ChatDeleteTitle).into());
                app.set_confirm_description(
                    trf(locale, Msg::ChatDeleteDescription, &[("name", &title)]).into(),
                );
                app.set_confirm_label(tr(locale, Msg::CommonDelete).into());
                app.set_confirm_danger(true);
                app.set_confirm_busy(false);
                app.set_active_prompt_kind("confirm".into());
            }
        });
    }

    // Command Library & Command Modal
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_open_command_library(move || {
            let mut s = st.borrow_mut();
            if let Some(app) = weak.upgrade() {
                open_modal(&app, &mut s, "command-library");
                render::sync_command_library_modal(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_cmd_lib_search_changed(move |q| {
            let s = st.borrow();
            if let Some(app) = weak.upgrade() {
                app.set_cmd_library_search(q);
                render::sync_command_library_modal(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_cmd_new(move || {
            let mut s = st.borrow_mut();
            s.editing_command_id = None;
            s.cmd_selected_servers.clear();
            if let Some(app) = weak.upgrade() {
                app.set_cmd_modal_alias("".into());
                app.set_cmd_modal_command("".into());
                app.set_cmd_modal_scope("global".into());
                app.set_cmd_modal_error("".into());
                app.set_cmd_modal_saving(false);
                render::sync_command_modal(&app, &s);
                open_modal(&app, &mut s, "command");
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_cmd_edit(move |id| {
            let mut s = st.borrow_mut();
            let Some(cmd) = s
                .custom_commands
                .iter()
                .find(|c| c.id == id.as_str())
                .cloned()
            else {
                return;
            };
            s.editing_command_id = Some(cmd.id);
            s.cmd_selected_servers = cmd.server_ids.into_iter().collect();
            if let Some(app) = weak.upgrade() {
                app.set_cmd_modal_alias(cmd.alias.into());
                app.set_cmd_modal_command(cmd.command.into());
                app.set_cmd_modal_scope(
                    match cmd.scope {
                        CommandScope::Global => "global",
                        CommandScope::Server => "server",
                    }
                    .into(),
                );
                app.set_cmd_modal_error("".into());
                app.set_cmd_modal_saving(false);
                render::sync_command_modal(&app, &s);
                open_modal(&app, &mut s, "command");
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_cmd_delete(move |id| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(cmd) = s
                .custom_commands
                .iter()
                .find(|c| c.id == id.as_str())
                .cloned()
            else {
                return;
            };
            let display = if cmd.alias.is_empty() {
                cmd.command.clone()
            } else {
                cmd.alias.clone()
            };
            s.confirm_state = Some(ConfirmAction::DeleteCustomCommand(cmd));
            if let Some(app) = weak.upgrade() {
                app.set_confirm_title(tr(locale, Msg::CommandLibraryDeleteTitle).into());
                app.set_confirm_description(
                    trf(
                        locale,
                        Msg::CommandLibraryDeleteDescription,
                        &[("name", &display)],
                    )
                    .into(),
                );
                app.set_confirm_label(tr(locale, Msg::CommonDelete).into());
                app.set_confirm_danger(true);
                app.set_confirm_busy(false);
                app.set_active_prompt_kind("confirm".into());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_cmd_toggle_server(move |id| {
            let mut s = st.borrow_mut();
            let id = id.to_string();
            if s.cmd_selected_servers.contains(&id) {
                s.cmd_selected_servers.remove(&id);
            } else {
                s.cmd_selected_servers.insert(id);
            }
            if let Some(app) = weak.upgrade() {
                render::sync_command_modal(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_cmd_save(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let scope = if app.get_cmd_modal_scope().as_str() == "server" {
                CommandScope::Server
            } else {
                CommandScope::Global
            };
            let alias = app.get_cmd_modal_alias().trim().to_string();
            let command = app.get_cmd_modal_command().to_string();
            let server_ids: Vec<String> = s
                .profiles
                .iter()
                .filter(|p| s.cmd_selected_servers.contains(&p.id))
                .map(|p| p.id.clone())
                .collect();
            if scope == CommandScope::Server && server_ids.is_empty() {
                app.set_cmd_modal_error(tr(locale, Msg::CommandLibraryServersRequired).into());
                return;
            }
            match s.backend.save_custom_command(SaveCustomCommandRequest {
                id: s.editing_command_id.clone(),
                alias: if alias.is_empty() { None } else { Some(alias) },
                command,
                scope,
                server_ids,
            }) {
                Ok(cmds) => {
                    s.custom_commands = cmds;
                    s.editing_command_id = None;
                    open_modal(&app, &mut s, "command-library");
                    render::sync_command_library_modal(&app, &s);
                    render::sync_sidebar(&app, &s);
                    terminal_ctrl::recompute_active_palette(&mut s);
                }
                Err(err) => {
                    app.set_cmd_modal_error(translate_error(locale, &err).into());
                }
            }
        });
    }

    // Port Forwards Modal
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_open_forwards(move || {
            let mut s = st.borrow_mut();
            let Some((sid, is_local)) = s
                .active_tab()
                .map(|t| (t.session_id.clone(), t.is_local))
            else {
                return;
            };
            if is_local {
                return;
            }
            s.forward_session_id = Some(sid.clone());
            s.forward_active_list.clear();
            if let Some(app) = weak.upgrade() {
                app.set_fwd_modal_error("".into());
                app.set_fwd_modal_busy(false);
                open_modal(&app, &mut s, "forward");
                render::sync_forward_modal(&app, &s);
            }
            refresh_port_forwards(&mut s, sid);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_fwd_start(move || {
            let s = st.borrow();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let Some(sid) = s.forward_session_id.clone() else {
                return;
            };
            let kind = app.get_fwd_modal_kind().to_string();
            let bh = app.get_fwd_modal_bind_host().to_string();
            let bp = app.get_fwd_modal_bind_port().to_string();
            let th = app.get_fwd_modal_target_host().to_string();
            let tp = app.get_fwd_modal_target_port().to_string();
            match parse_forward_inputs(locale, &kind, &bh, &bp, &th, &tp) {
                Ok((fk, bind_host, bind_port, target_host, target_port)) => {
                    app.set_fwd_modal_error("".into());
                    app.set_fwd_modal_busy(true);
                    let backend = s.backend.clone();
                    let tx = s.ui_tx.clone();
                    let sid_2 = sid.clone();
                    s.rt.spawn(async move {
                        let err = backend
                            .start_port_forward(StartForwardRequest {
                                session_id: sid_2.clone(),
                                kind: fk,
                                bind_host,
                                bind_port,
                                target_host,
                                target_port,
                            })
                            .await
                            .err();
                        let _ = tx.send(UiMsg::ForwardOpDone {
                            session_id: sid_2,
                            error: err,
                        });
                        let _ = slint::invoke_from_event_loop(|| {});
                    });
                }
                Err(msg) => {
                    app.set_fwd_modal_error(msg.into());
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_fwd_start_saved(move |rule| {
            let s = st.borrow();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let Some(sid) = s.forward_session_id.clone() else {
                return;
            };
            match parse_forward_inputs(
                locale,
                rule.kind.as_str(),
                rule.bind_host.as_str(),
                rule.bind_port.as_str(),
                rule.target_host.as_str(),
                rule.target_port.as_str(),
            ) {
                Ok((fk, bind_host, bind_port, target_host, target_port)) => {
                    app.set_fwd_modal_error("".into());
                    app.set_fwd_modal_busy(true);
                    let backend = s.backend.clone();
                    let tx = s.ui_tx.clone();
                    s.rt.spawn(async move {
                        let err = backend
                            .start_port_forward(StartForwardRequest {
                                session_id: sid.clone(),
                                kind: fk,
                                bind_host,
                                bind_port,
                                target_host,
                                target_port,
                            })
                            .await
                            .err();
                        let _ = tx.send(UiMsg::ForwardOpDone {
                            session_id: sid,
                            error: err,
                        });
                        let _ = slint::invoke_from_event_loop(|| {});
                    });
                }
                Err(msg) => {
                    app.set_fwd_modal_error(msg.into());
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_fwd_stop(move |id| {
            let s = st.borrow();
            let Some(sid) = s.forward_session_id.clone() else {
                return;
            };
            if let Some(app) = weak.upgrade() {
                app.set_fwd_modal_error("".into());
                app.set_fwd_modal_busy(true);
            }
            let fid = id.to_string();
            let backend = s.backend.clone();
            let tx = s.ui_tx.clone();
            s.rt.spawn(async move {
                let err = backend.stop_port_forward(&fid).await.err();
                let _ = tx.send(UiMsg::ForwardOpDone {
                    session_id: sid,
                    error: err,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        });
    }

    // HostKey & KnownHosts
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_hk_trust(move || {
            let mut s = st.borrow_mut();
            let Some(hk) = s.host_key_prompt.as_mut() else {
                return;
            };
            if hk.busy {
                return;
            }
            hk.busy = true;
            let mut req = clone_connect_req(&hk.req);
            req.trusted_fingerprint = Some(hk.fingerprint.clone());
            req.replace_host_key = hk.is_changed;
            let pid = hk.pending_profile_id.clone();
            let target_tab_id = hk.target_tab_id.clone();
            let target_project_id = hk.target_project_id.clone();
            if let Some(app) = weak.upgrade() {
                render::sync_host_key_modal(&app, &s);
            }

            let (title, is_local, forwards) = pid
                .as_deref()
                .and_then(|id| s.profiles.iter().find(|p| p.id == id))
                .map(|p| {
                    (
                        render::display_profile_name(p, s.locale()),
                        p.is_local,
                        p.port_forwards.clone(),
                    )
                })
                .unwrap_or_else(|| (format!("{}@{}", req.username, req.host), false, Vec::new()));

            launch_connect(
                &mut s,
                pid,
                target_project_id,
                target_tab_id,
                title,
                is_local,
                forwards,
                req,
            );
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_known_host_remove(move |hp| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            match s.backend.remove_known_host(hp.as_str()) {
                Ok(hosts) => {
                    s.known_hosts = hosts;
                    if let Some(app) = weak.upgrade() {
                        render::sync_known_hosts(&app, &s);
                    }
                }
                Err(err) => {
                    s.show_toast(translate_error(locale, &err), true);
                }
            }
        });
    }

    // Settings & AI provider settings
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_settings_set_theme(move |theme| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            match s.backend.set_theme(theme.as_str()) {
                Ok(settings) => {
                    s.settings = settings;
                    if let Some(app) = weak.upgrade() {
                        render::sync_all(&app, &mut s);
                    }
                }
                Err(err) => {
                    s.show_toast(translate_error(locale, &err), true);
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_settings_set_locale(move |loc| {
            let mut s = st.borrow_mut();
            let cur_locale = s.locale();
            let arg = if loc.as_str() == "auto" {
                None
            } else {
                Some(loc.as_str())
            };
            match s.backend.set_locale(arg) {
                Ok(settings) => {
                    s.settings = settings;
                    if let Some(app) = weak.upgrade() {
                        render::sync_all(&app, &mut s);
                    }
                }
                Err(err) => {
                    s.show_toast(translate_error(cur_locale, &err), true);
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_settings_toggle_preview_local(move |local| {
            let s = st.borrow();
            if let Some(app) = weak.upgrade() {
                app.set_settings_preview_local(local);
                render::sync_settings_preview(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        app.on_settings_set_term_font(move |id| {
            let mut s = st.borrow_mut();
            let mut term = s.settings.terminal.clone();
            term.font_family = id.to_string();
            save_and_sync_terminal_settings(&mut s, term);
        });
    }
    {
        let st = state.clone();
        app.on_settings_change_term_font_size(move |delta| {
            let mut s = st.borrow_mut();
            let mut term = s.settings.terminal.clone();
            term.font_size = (i16::from(term.font_size) + delta as i16).clamp(10, 24) as u8;
            save_and_sync_terminal_settings(&mut s, term);
        });
    }
    {
        let st = state.clone();
        app.on_settings_set_term_scheme(move |id| {
            let mut s = st.borrow_mut();
            let mut term = s.settings.terminal.clone();
            term.color_scheme = id.to_string();
            save_and_sync_terminal_settings(&mut s, term);
        });
    }
    {
        let st = state.clone();
        app.on_settings_set_term_cursor_style(move |style| {
            let mut s = st.borrow_mut();
            let mut term = s.settings.terminal.clone();
            term.cursor_style = style.to_string();
            save_and_sync_terminal_settings(&mut s, term);
        });
    }
    {
        let st = state.clone();
        app.on_settings_set_term_cursor_blink(move |blink| {
            let mut s = st.borrow_mut();
            let mut term = s.settings.terminal.clone();
            term.cursor_blink = blink;
            save_and_sync_terminal_settings(&mut s, term);
        });
    }
    {
        let st = state.clone();
        app.on_settings_set_term_completion(move |enabled| {
            let mut s = st.borrow_mut();
            let mut term = s.settings.terminal.clone();
            term.command_completion = enabled;
            save_and_sync_terminal_settings(&mut s, term);
        });
    }
    {
        let st = state.clone();
        app.on_settings_set_term_local_mode(move |mode| {
            let mut s = st.borrow_mut();
            let mut term = s.settings.terminal.clone();
            term.local_mode = mode.to_string();
            term.local_independent = mode.as_str() == "native";
            save_and_sync_terminal_settings(&mut s, term);
        });
    }

    // AI settings tab
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_set_search_changed(move |q| {
            let s = st.borrow();
            if let Some(app) = weak.upgrade() {
                app.set_ai_set_search(q);
                render::sync_ai_settings_tab(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_set_select_provider(move |id| {
            let mut s = st.borrow_mut();
            let pid = id.to_string();
            s.ai_set_selected_provider = pid.clone();
            s.ai_set_fetched_models = s
                .ai_config
                .as_ref()
                .and_then(|c| c.providers.iter().find(|p| p.id == pid))
                .map(|p| p.models.clone())
                .unwrap_or_default();
            if let Some(app) = weak.upgrade() {
                load_ai_provider_fields(&app, &s, &pid);
                render::sync_ai_settings_tab(&app, &s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_set_reset_url(move || {
            let s = st.borrow();
            let preset = get_provider_preset(&s.ai_set_selected_provider);
            if let Some(app) = weak.upgrade() {
                app.set_ai_set_base_url(preset.base_url.into());
                app.set_ai_set_error("".into());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_set_clear_key(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let pid = s.ai_set_selected_provider.clone();
            let base_url = app.get_ai_set_base_url().trim().to_string();
            let model = app.get_ai_set_model().trim().to_string();
            let active_pid = s
                .ai_config
                .as_ref()
                .map(|c| c.active_provider.clone())
                .unwrap_or_default();
            let activate = active_pid == pid;
            match s.backend.ai_save_config(SaveAiConfigRequest {
                provider_id: Some(pid.clone()),
                base_url,
                model,
                models: None,
                activate,
                api_key: None,
                clear_api_key: true,
            }) {
                Ok(cfg) => {
                    s.ai_config = Some(cfg);
                    app.set_ai_set_api_key("".into());
                    app.set_ai_set_error("".into());
                    render::sync_ai_settings_tab(&app, &s);
                    render::sync_sidebar(&app, &s);
                    render::sync_ai_panel(&app, &s);
                }
                Err(err) => {
                    app.set_ai_set_error(translate_error(locale, &err).into());
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_set_fetch_models(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let pid = s.ai_set_selected_provider.clone();
            let base_url = app.get_ai_set_base_url().trim().to_string();
            let model = app.get_ai_set_model().trim().to_string();
            let api_key = app.get_ai_set_api_key().trim().to_string();

            if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
                app.set_ai_set_error(tr(locale, Msg::AiSettingsBaseUrlInvalid).into());
                return;
            }
            let has_saved_key = s
                .ai_config
                .as_ref()
                .and_then(|c| c.providers.iter().find(|p| p.id == pid))
                .is_some_and(|p| p.has_api_key);
            if api_key.is_empty() && !has_saved_key && !is_local_endpoint(&base_url) {
                app.set_ai_set_error(tr(locale, Msg::AiSettingsKeyRequired).into());
                return;
            }

            let active_pid = s
                .ai_config
                .as_ref()
                .map(|c| c.active_provider.clone())
                .unwrap_or_default();
            if let Ok(cfg) = s.backend.ai_save_config(SaveAiConfigRequest {
                provider_id: Some(pid.clone()),
                base_url,
                model: if model.is_empty() {
                    get_provider_preset(&pid)
                        .models
                        .first()
                        .copied()
                        .unwrap_or("default")
                        .to_string()
                } else {
                    model
                },
                models: None,
                activate: active_pid == pid,
                api_key: if api_key.is_empty() {
                    None
                } else {
                    Some(api_key)
                },
                clear_api_key: false,
            }) {
                s.ai_config = Some(cfg);
            }

            app.set_ai_set_error("".into());
            app.set_ai_set_fetching(true);
            let backend = s.backend.clone();
            let tx = s.ui_tx.clone();
            s.rt.spawn(async move {
                let result = backend.ai_list_models(Some(pid.clone())).await;
                let _ = tx.send(UiMsg::AiModelsFetched {
                    provider_id: pid,
                    result,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_set_save(move |activate| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let pid = s.ai_set_selected_provider.clone();
            let base_url = app.get_ai_set_base_url().trim().to_string();
            let model = app.get_ai_set_model().trim().to_string();
            let api_key = app.get_ai_set_api_key().trim().to_string();

            if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
                app.set_ai_set_error(tr(locale, Msg::AiSettingsBaseUrlInvalid).into());
                return;
            }
            if model.is_empty() {
                app.set_ai_set_error(tr(locale, Msg::AiSettingsModelRequired).into());
                return;
            }
            let has_saved_key = s
                .ai_config
                .as_ref()
                .and_then(|c| c.providers.iter().find(|p| p.id == pid))
                .is_some_and(|p| p.has_api_key);
            if api_key.is_empty() && !has_saved_key && !is_local_endpoint(&base_url) {
                app.set_ai_set_error(tr(locale, Msg::AiSettingsKeyRequired).into());
                return;
            }

            let models = if s.ai_set_fetched_models.is_empty() {
                None
            } else {
                Some(s.ai_set_fetched_models.clone())
            };

            match s.backend.ai_save_config(SaveAiConfigRequest {
                provider_id: Some(pid),
                base_url,
                model,
                models,
                activate,
                api_key: if api_key.is_empty() {
                    None
                } else {
                    Some(api_key)
                },
                clear_api_key: false,
            }) {
                Ok(cfg) => {
                    s.ai_config = Some(cfg);
                    app.set_ai_set_api_key("".into());
                    app.set_ai_set_error("".into());
                    app.set_ai_set_saved_hint(tr(locale, Msg::AiSettingsSavedHint).into());
                    render::sync_ai_settings_tab(&app, &s);
                    render::sync_sidebar(&app, &s);
                    render::sync_ai_panel(&app, &s);
                }
                Err(err) => {
                    app.set_ai_set_error(translate_error(locale, &err).into());
                }
            }
        });
    }

    // Backup Modal
    {
        let st = state.clone();
        app.on_backup_change_import_file(move || {
            let s = st.borrow();
            open_backup_import_picker(&s);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_backup_submit(move || {
            let s = st.borrow();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let Some(mode) = s.backup_mode.clone() else {
                return;
            };
            match mode {
                BackupMode::Export => {
                    let include_secrets = app.get_backup_include_secrets();
                    let pass = app.get_backup_passphrase().to_string();
                    let confirm = app.get_backup_confirm_passphrase().to_string();
                    if include_secrets {
                        if pass.trim().is_empty() {
                            app.set_backup_error(
                                tr(locale, Msg::BackupExportPassphraseRequired).into(),
                            );
                            return;
                        }
                        if pass != confirm {
                            app.set_backup_error(
                                tr(locale, Msg::BackupExportPassphraseMismatch).into(),
                            );
                            return;
                        }
                    }
                    app.set_backup_error("".into());
                    app.set_backup_busy(true);
                    let dialog_title = tr(locale, Msg::BackupDialogExportTitle).to_string();
                    let backend = s.backend.clone();
                    let tx = s.ui_tx.clone();
                    let weak_2 = weak.clone();
                    s.rt.spawn(async move {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title(&dialog_title)
                            .set_file_name("flintssh-backup.json")
                            .add_filter("FlintSSH Backup", &["json"])
                            .save_file()
                            .await;
                        let Some(file) = picked else {
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(app) = weak_2.upgrade() {
                                    app.set_backup_busy(false);
                                }
                            });
                            return;
                        };
                        let res = backend
                            .export_backup(BackupExportRequest {
                                file_path: file.path().to_string_lossy().to_string(),
                                include_secrets,
                                passphrase: if include_secrets { Some(pass) } else { None },
                            })
                            .await;
                        let _ = tx.send(UiMsg::BackupExportDone(res));
                        let _ = slint::invoke_from_event_loop(|| {});
                    });
                }
                BackupMode::Import { file_path, preview } => {
                    let skip_secrets = app.get_backup_skip_secrets();
                    let overwrite_settings = app.get_backup_overwrite_settings();
                    let pass = app.get_backup_passphrase().to_string();
                    if preview.encrypted && !skip_secrets && pass.trim().is_empty() {
                        app.set_backup_error(tr(locale, Msg::ErrorBackupPassphraseRequired).into());
                        return;
                    }
                    app.set_backup_error("".into());
                    app.set_backup_busy(true);
                    let backend = s.backend.clone();
                    let tx = s.ui_tx.clone();
                    s.rt.spawn(async move {
                        let res = backend
                            .import_backup(BackupImportRequest {
                                file_path,
                                passphrase: if preview.encrypted && !skip_secrets {
                                    Some(pass)
                                } else {
                                    None
                                },
                                skip_secrets,
                                overwrite_settings,
                            })
                            .await;
                        let _ = tx.send(UiMsg::BackupImportDone(res));
                        let _ = slint::invoke_from_event_loop(|| {});
                    });
                }
            }
        });
    }

    // Modal & Prompt Overlays + Toast
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_close_modal(move || {
            let mut s = st.borrow_mut();
            if let Some(app) = weak.upgrade() {
                close_active_modal(&app, &mut s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_confirm_cancel(move || {
            let mut s = st.borrow_mut();
            s.confirm_state = None;
            if let Some(app) = weak.upgrade() {
                app.set_confirm_busy(false);
                app.set_active_prompt_kind("".into());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_confirm_ok(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            handle_confirm_ok(&app, &mut s);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_text_prompt_cancel(move || {
            let mut s = st.borrow_mut();
            s.text_prompt_state = None;
            if let Some(app) = weak.upgrade() {
                app.set_text_prompt_error("".into());
                app.set_active_prompt_kind("".into());
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_text_prompt_submit(move |val| {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            handle_text_prompt_submit(&app, &mut s, val.to_string());
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_dismiss_toast(move || {
            let mut s = st.borrow_mut();
            s.toast_nonce += 1;
            if let Some(app) = weak.upgrade() {
                app.set_toast_message("".into());
            }
        });
    }

    // Software Update Callbacks
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_open_update_modal(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            render::sync_update_ui(&app, &s);
            open_modal(&app, &mut s, "update");
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_settings_set_auto_check_updates(move |enabled| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            match s.backend.set_auto_check_updates(enabled) {
                Ok(settings) => {
                    s.settings = settings;
                    if let Some(app) = weak.upgrade() {
                        render::sync_update_ui(&app, &s);
                    }
                }
                Err(err) => {
                    s.show_toast(translate_error(locale, &err), true);
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_update_check_or_open(move || {
            let mut s = st.borrow_mut();
            match &s.update.phase {
                UpdatePhase::Available(_)
                | UpdatePhase::Downloading { .. }
                | UpdatePhase::ReadyToRestart { .. } => {
                    if let Some(app) = weak.upgrade() {
                        render::sync_update_ui(&app, &s);
                        open_modal(&app, &mut s, "update");
                    }
                }
                UpdatePhase::Idle | UpdatePhase::UpToDate => {
                    spawn_update_check(&mut s, false, std::time::Duration::ZERO);
                }
                UpdatePhase::Checking => {}
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_update_start_download(move || {
            let mut s = st.borrow_mut();
            let UpdatePhase::Available(info) = s.update.phase.clone() else {
                return;
            };
            let token = tokio_util::sync::CancellationToken::new();
            s.update.error = None;
            s.update.phase = UpdatePhase::Downloading {
                info: info.clone(),
                downloaded: 0,
                total: info.asset_size,
                cancel: token.clone(),
            };
            if let Some(app) = weak.upgrade() {
                render::sync_update_ui(&app, &s);
            }

            let tx = s.ui_tx.clone();
            let tx_prog = tx.clone();
            s.rt.spawn(async move {
                let result = crate::updater::download_and_stage_update(
                    info.clone(),
                    token,
                    move |downloaded, total| {
                        let _ = tx_prog.send(UiMsg::UpdateDownloadProgress { downloaded, total });
                        let _ = slint::invoke_from_event_loop(|| {});
                    },
                )
                .await;
                let _ = tx.send(UiMsg::UpdateDownloadDone { info, result });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_update_cancel_download(move || {
            let mut s = st.borrow_mut();
            if let UpdatePhase::Downloading { info, cancel, .. } = s.update.phase.clone() {
                cancel.cancel();
                s.update.error = None;
                s.update.phase = UpdatePhase::Available(info);
                if let Some(app) = weak.upgrade() {
                    render::sync_update_ui(&app, &s);
                }
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_update_restart_and_apply(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let UpdatePhase::ReadyToRestart { staged_path, .. } = s.update.phase.clone() else {
                return;
            };
            match crate::updater::apply_staged_update_and_restart(&staged_path) {
                Ok(()) => {
                    let _ = slint::quit_event_loop();
                }
                Err(err) => {
                    let msg = translate_error(locale, &err);
                    s.update.error = Some(msg.clone());
                    if let Some(app) = weak.upgrade() {
                        render::sync_update_ui(&app, &s);
                    }
                    s.show_toast(msg, true);
                }
            }
        });
    }
    {
        let st = state.clone();
        app.on_update_open_release_page(move || {
            let mut s = st.borrow_mut();
            let url = match &s.update.phase {
                UpdatePhase::Available(info)
                | UpdatePhase::Downloading { info, .. }
                | UpdatePhase::ReadyToRestart { info, .. } => info.html_url.clone(),
                _ => crate::updater::releases_page_url(),
            };
            if crate::updater::open_https_url_in_browser(&url).is_err() {
                terminal_ctrl::copy_to_clipboard(&url);
                let msg = format!("{}: {url}", tr(s.locale(), Msg::TerminalCopied));
                s.show_toast(msg, false);
            }
        });
    }
}

fn st_show_error_toast(st: &mut UiState, msg: Msg) {
    let text = tr(st.locale(), msg).to_string();
    st.show_toast(text, true);
}

fn save_and_sync_terminal_settings(st: &mut UiState, term: crate::models::TerminalSettings) {
    let locale = st.locale();
    match st.backend.set_terminal_settings(term) {
        Ok(settings) => {
            st.settings = settings;
            if let Some(app) = st.weak.upgrade() {
                render::sync_theme_and_terminal_appearance(&app, st);
                render::sync_settings_preview(&app, st);
                render::sync_terminal_viewport(&app, st);
            }
            terminal_ctrl::recompute_active_palette(st);
        }
        Err(err) => {
            st.show_toast(translate_error(locale, &err), true);
        }
    }
}

fn activate_quick_search_item(app: &AppWindow, st: &mut UiState, idx: usize) {
    let Some((kind, id, project_id)) = st.qs_results.get(idx).cloned() else {
        return;
    };
    close_active_modal(app, st);
    match kind.as_str() {
        "project" => {
            switch_active_project(st, app, id);
        }
        "server" => {
            connect_profile_internal(st, &id, None, true);
        }
        "chat" => {
            select_chat_internal(st, app, project_id, id);
        }
        "command" => {
            if let Some(cmd) = st.custom_commands.iter().find(|c| c.id == id).cloned() {
                if let Some(tab) = st.active_tab() {
                    if tab.status == "connected" {
                        let sid = tab.session_id.clone();
                        let tid = tab.active_terminal_id.clone();
                        let bytes = cmd.command.into_bytes();
                        let backend = st.backend.clone();
                        st.rt.spawn(async move {
                            let _ = backend.ssh_write(&sid, &tid, bytes).await;
                        });
                        app.invoke_focus_terminal_view();
                        return;
                    }
                }
                terminal_ctrl::copy_to_clipboard(&cmd.command);
                st.show_toast(tr(st.locale(), Msg::TerminalCopied), false);
            }
        }
        _ => {}
    }
}

fn handle_conn_submit(app: &AppWindow, st: &mut UiState, also_connect: bool) {
    let locale = st.locale();
    let Some(mode) = st.conn_modal.as_ref().map(|c| c.mode.clone()) else {
        return;
    };

    let set_err = |msg: String, st: &mut UiState, app: &AppWindow| {
        if let Some(conn) = st.conn_modal.as_mut() {
            conn.busy = false;
            conn.error = Some(msg);
        }
        render::sync_connection_modal(app, st);
    };

    match mode {
        ConnModalMode::PromptSecret { profile_id, .. } => {
            let Some(profile) = st.profiles.iter().find(|p| p.id == profile_id).cloned() else {
                close_active_modal(app, st);
                return;
            };
            let secret = app.get_conn_secret().to_string();
            let save_secret = app.get_conn_save_secret();
            if profile.auth_type == AuthType::Password && secret.is_empty() {
                set_err(tr(locale, Msg::ErrorAuthPasswordRequired).into(), st, app);
                return;
            }
            if save_secret && !secret.is_empty() {
                if let Err(err) = st.backend.save_profile(SaveProfileRequest {
                    id: Some(profile.id.clone()),
                    name: profile.name.clone(),
                    host: profile.host.clone(),
                    port: profile.port,
                    username: profile.username.clone(),
                    auth_type: profile.auth_type,
                    private_key_path: profile.private_key_path.clone(),
                    save_secret: true,
                    secret: Some(secret.clone()),
                    clear_secret: false,
                    ai_share_account: profile.ai_share_account,
                    ai_username: profile.ai_username.clone(),
                    ai_secret: None,
                    clear_ai_secret: false,
                    port_forwards: profile.port_forwards.clone(),
                }) {
                    set_err(translate_error(locale, &err), st, app);
                    return;
                }
                st.profiles = st.backend.list_profiles().unwrap_or_default();
                render::sync_sidebar(app, st);
                render::sync_workspace(app, st);
            }

            if let Some(conn) = st.conn_modal.as_mut() {
                conn.busy = true;
                conn.error = None;
            }
            render::sync_connection_modal(app, st);

            let title = render::display_profile_name(&profile, locale);
            let req = build_profile_connect_request(
                &profile,
                u32::from(st.term_cols.max(20)),
                u32::from(st.term_rows.max(5)),
                Some(secret),
                None,
                false,
            );
            let project_id = st.active_project_id.clone();
            let replace_tab_id = st.reconnecting_tab.clone();
            launch_connect(
                st,
                Some(profile.id),
                project_id,
                replace_tab_id,
                title,
                profile.is_local,
                profile.port_forwards,
                req,
            );
        }
        ConnModalMode::Quick | ConnModalMode::Create | ConnModalMode::Edit { .. } => {
            let is_quick = matches!(mode, ConnModalMode::Quick);
            let editing_id = match &mode {
                ConnModalMode::Edit { profile_id } => Some(profile_id.clone()),
                _ => None,
            };

            let raw_name = app.get_conn_name().trim().to_string();
            let host = app.get_conn_host().trim().to_string();
            let port_str = app.get_conn_port().trim().to_string();
            let username = app.get_conn_username().trim().to_string();
            let auth_type = if app.get_conn_auth_type().as_str() == "private_key" {
                AuthType::PrivateKey
            } else {
                AuthType::Password
            };
            let pk_path = app.get_conn_private_key_path().trim().to_string();
            let secret = app.get_conn_secret().to_string();
            let save_secret = app.get_conn_save_secret();
            let ai_share = if is_quick { true } else { app.get_conn_ai_share() };
            let ai_username = app.get_conn_ai_username().trim().to_string();
            let ai_secret = app.get_conn_ai_secret().to_string();

            let Ok(port) = port_str.parse::<u16>().ok().filter(|p| *p > 0).ok_or(()) else {
                set_err(tr(locale, Msg::ForwardInvalidPort).into(), st, app);
                return;
            };
            if host.is_empty() || username.is_empty() {
                let err = if host.is_empty() {
                    AppError::InvalidInput("Host cannot be empty".to_string())
                } else {
                    AppError::InvalidInput("Username cannot be empty".to_string())
                };
                set_err(translate_error(locale, &err), st, app);
                return;
            }
            if auth_type == AuthType::PrivateKey && pk_path.is_empty() {
                set_err(
                    tr(locale, Msg::ErrorAuthPrivateKeyPathRequired).into(),
                    st,
                    app,
                );
                return;
            }

            let name = if raw_name.is_empty() {
                format!("{username}@{host}")
            } else {
                raw_name
            };
            let port_forwards = st
                .conn_modal
                .as_ref()
                .map(|c| c.port_forwards.clone())
                .unwrap_or_default();

            let (profile_id, final_forwards) = if !is_quick || save_secret {
                let prev_ids: HashSet<String> = st.profiles.iter().map(|p| p.id.clone()).collect();
                match st.backend.save_profile(SaveProfileRequest {
                    id: editing_id.clone(),
                    name: name.clone(),
                    host: host.clone(),
                    port,
                    username: username.clone(),
                    auth_type,
                    private_key_path: if auth_type == AuthType::PrivateKey {
                        Some(pk_path.clone())
                    } else {
                        None
                    },
                    save_secret,
                    secret: if secret.is_empty() {
                        None
                    } else {
                        Some(secret.clone())
                    },
                    clear_secret: !save_secret && editing_id.is_some(),
                    ai_share_account: ai_share,
                    ai_username: ai_username.clone(),
                    ai_secret: if ai_secret.is_empty() {
                        None
                    } else {
                        Some(ai_secret.clone())
                    },
                    clear_ai_secret: ai_share,
                    port_forwards: port_forwards.clone(),
                }) {
                    Ok(profiles) => {
                        st.profiles = profiles;
                        let saved_id = editing_id.clone().or_else(|| {
                            st.profiles
                                .iter()
                                .find(|p| !prev_ids.contains(&p.id))
                                .map(|p| p.id.clone())
                        });
                        render::sync_sidebar(app, st);
                        render::sync_server_library_modal(app, st);
                        render::sync_workspace(app, st);
                        render::sync_project_modal(app, st);
                        (saved_id, port_forwards)
                    }
                    Err(err) => {
                        set_err(translate_error(locale, &err), st, app);
                        return;
                    }
                }
            } else {
                (None, port_forwards)
            };

            if !also_connect && !is_quick {
                close_active_modal(app, st);
                return;
            }

            if let Some(conn) = st.conn_modal.as_mut() {
                conn.busy = true;
                conn.error = None;
            }
            render::sync_connection_modal(app, st);

            let (password, passphrase) = match auth_type {
                AuthType::Password => (if secret.is_empty() { None } else { Some(secret) }, None),
                AuthType::PrivateKey => (None, if secret.is_empty() { None } else { Some(secret) }),
            };
            let req = ConnectRequest {
                profile_id: profile_id.clone(),
                host,
                port,
                username,
                auth_type,
                password,
                private_key_path: if auth_type == AuthType::PrivateKey {
                    Some(pk_path)
                } else {
                    None
                },
                passphrase,
                ai_share_account: ai_share,
                ai_username,
                ai_password: if !ai_share && !ai_secret.is_empty() {
                    Some(ai_secret)
                } else {
                    None
                },
                port_forwards: final_forwards.clone(),
                trusted_fingerprint: None,
                replace_host_key: false,
                cols: u32::from(st.term_cols.max(20)),
                rows: u32::from(st.term_rows.max(5)),
            };
            let project_id = st.active_project_id.clone();
            launch_connect(
                st,
                profile_id,
                project_id,
                None,
                name,
                false,
                final_forwards,
                req,
            );
        }
    }
}

fn handle_confirm_ok(app: &AppWindow, st: &mut UiState) {
    let locale = st.locale();
    let Some(action) = st.confirm_state.take() else {
        app.set_active_prompt_kind("".into());
        return;
    };
    app.set_active_prompt_kind("".into());
    app.set_confirm_busy(false);

    match action {
        ConfirmAction::DeleteProfile(profile) => {
            match st.backend.delete_profile(&profile.id) {
                Ok(profiles) => {
                    st.profiles = profiles;
                    st.projects = st.backend.list_projects().unwrap_or_else(|_| st.projects.clone());
                    st.custom_commands = st
                        .backend
                        .list_custom_commands()
                        .unwrap_or_else(|_| st.custom_commands.clone());
                    render::sync_server_library_modal(app, st);
                    render::sync_sidebar(app, st);
                    render::sync_workspace(app, st);
                }
                Err(err) => {
                    st.show_toast(translate_error(locale, &err), true);
                }
            }
        }
        ConfirmAction::DeleteProject(project) => {
            match st.backend.delete_project(&project.id) {
                Ok(projects) => {
                    st.projects = projects;
                    st.chats_by_project.remove(&project.id);
                    st.ai_terminal_entries_by_project.remove(&project.id);
                    if st.active_project_id.as_deref() == Some(project.id.as_str()) {
                        let next_pid = st.projects.first().map(|p| p.id.clone());
                        if let Some(pid) = next_pid {
                            switch_active_project(st, app, pid);
                        } else {
                            st.active_project_id = None;
                            st.active_chat_id = None;
                            st.active_tab_id =
                                st.tabs.iter().find(|t| t.project_id.is_none()).map(|t| t.tab_id.clone());
                            render::sync_sidebar(app, st);
                            render::sync_workspace(app, st);
                            render::sync_ai_panel(app, st);
                        }
                    } else {
                        render::sync_sidebar(app, st);
                    }
                }
                Err(err) => {
                    st.show_toast(translate_error(locale, &err), true);
                }
            }
        }
        ConfirmAction::DeleteChat {
            project_id,
            chat_id,
        } => {
            match st.backend.delete_chat_session(&chat_id) {
                Ok(()) => {
                    if let Some(list) = st.chats_by_project.get_mut(&project_id) {
                        list.retain(|c| c.id != chat_id);
                    }
                    st.messages_by_chat.remove(&chat_id);
                    if st.active_chat_id.as_deref() == Some(chat_id.as_str()) {
                        let next_cid = st
                            .chats_by_project
                            .get(&project_id)
                            .and_then(|list| list.first())
                            .map(|c| c.id.clone());
                        st.active_chat_id = next_cid.clone();
                        if let Some(cid) = next_cid {
                            if !st.messages_by_chat.contains_key(&cid) {
                                if let Ok(chat) = st.backend.get_chat_session(&cid) {
                                    let msgs =
                                        crate::ai_presets::normalize_chat_messages(&chat.messages);
                                    st.messages_by_chat.insert(cid, msgs);
                                }
                            }
                        }
                    }
                    render::sync_sidebar(app, st);
                    render::sync_ai_panel(app, st);
                }
                Err(err) => {
                    st.show_toast(translate_error(locale, &err), true);
                }
            }
        }
        ConfirmAction::DeleteCustomCommand(cmd) => {
            match st.backend.delete_custom_command(&cmd.id) {
                Ok(cmds) => {
                    st.custom_commands = cmds;
                    render::sync_command_library_modal(app, st);
                    render::sync_sidebar(app, st);
                    terminal_ctrl::recompute_active_palette(st);
                }
                Err(err) => {
                    st.show_toast(translate_error(locale, &err), true);
                }
            }
        }
        ConfirmAction::SftpDelete {
            session_id,
            path,
            is_dir,
        } => {
            let parent = parent_of(&path);
            let backend = st.backend.clone();
            let tx = st.ui_tx.clone();
            st.rt.spawn(async move {
                let err = backend.sftp_delete(&session_id, &path, is_dir).await.err();
                let _ = tx.send(UiMsg::SftpOpDone {
                    session_id,
                    refresh_dir: if err.is_none() { Some(parent) } else { None },
                    error: err,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        }
        ConfirmAction::SftpOverwriteUpload {
            session_id,
            local_paths,
            remote_dir,
        } => {
            sftp_ctrl::spawn_upload_files(st, session_id, remote_dir, local_paths, true);
        }
        ConfirmAction::DiscardEditorChanges { reload } => {
            if reload {
                sftp_ctrl::reload_editor_file(st);
            } else {
                st.file_editor = None;
                st.active_modal = None;
                app.set_editor_content("".into());
                app.set_editor_find_query("".into());
                app.set_active_modal("".into());
                render::sync_file_editor_modal(app, st);
                if st.active_tab().is_some() {
                    app.invoke_focus_terminal_view();
                }
            }
        }
    }
}

fn handle_text_prompt_submit(app: &AppWindow, st: &mut UiState, val: String) {
    let trimmed = val.trim().to_string();
    if trimmed.is_empty() {
        app.set_text_prompt_error(
            tr(st.locale(), Msg::ErrorPathInvalidFilename)
                .replace("'{name}'", "")
                .into(),
        );
        return;
    }
    let Some(action) = st.text_prompt_state.take() else {
        app.set_active_prompt_kind("".into());
        return;
    };
    app.set_text_prompt_error("".into());
    app.set_active_prompt_kind("".into());

    match action {
        TextPromptAction::SftpMkdir {
            session_id,
            parent_dir,
        } => {
            let backend = st.backend.clone();
            let tx = st.ui_tx.clone();
            st.rt.spawn(async move {
                let err = backend.sftp_mkdir(&session_id, &parent_dir, &trimmed).await.err();
                let _ = tx.send(UiMsg::SftpOpDone {
                    session_id,
                    refresh_dir: if err.is_none() { Some(parent_dir) } else { None },
                    error: err,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        }
        TextPromptAction::SftpCreateFile {
            session_id,
            parent_dir,
        } => {
            let backend = st.backend.clone();
            let tx = st.ui_tx.clone();
            st.rt.spawn(async move {
                let result = backend
                    .sftp_create_file(&session_id, &parent_dir, &trimmed)
                    .await;
                let _ = tx.send(UiMsg::SftpFileCreated {
                    session_id,
                    parent_dir,
                    result,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        }
        TextPromptAction::SftpRename {
            session_id,
            old_path,
        } => {
            let parent = parent_of(&old_path);
            let backend = st.backend.clone();
            let tx = st.ui_tx.clone();
            st.rt.spawn(async move {
                let err = backend.sftp_rename(&session_id, &old_path, &trimmed).await.err();
                let _ = tx.send(UiMsg::SftpOpDone {
                    session_id,
                    refresh_dir: if err.is_none() { Some(parent) } else { None },
                    error: err,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        }
    }
}
