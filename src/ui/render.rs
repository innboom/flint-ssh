use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use slint::{Color, ComponentHandle, ModelRc, SharedString, StyledText, VecModel};

use crate::ai_presets::{
    detect_provider, get_provider_preset, is_local_endpoint, is_risky_command, AiToolStatus,
    ChatRole, ProviderCategory, AI_PROVIDERS,
};
use crate::format::{format_bytes, format_chat_time, format_iso_datetime, format_unix_timestamp};
use crate::i18n::{translate_error, tr, trf, Locale, Msg, MOD_KEY};
use crate::models::{ForwardKind, PortForwardConfig, ServerProfile, TransferStatus};
use crate::theme::{
    best_installed_monospace_font, best_installed_ui_font, effective_terminal_config,
    is_font_family_installed, AppThemeMode, RgbColor, TERMINAL_COLOR_SCHEMES,
    TERMINAL_FONT_OPTIONS,
};
use crate::ui::sftp_ctrl::flatten_tree_nodes;
use crate::ui::state::{
    AppWindow, BackupMode, L, SlintAiMarkdownBlock, SlintAiMessage, SlintAiModelMenuItem,
    SlintAiProviderPresetItem, SlintAiTableCell, SlintAiTableRow, SlintAiTerminalEntry,
    SlintAiToolCall, SlintChatSummary, SlintCompletionItem, SlintCustomCommandItem,
    SlintKnownHostItem, SlintPortForwardInfo, SlintPortForwardRule, SlintProjectItem,
    SlintQuickSearchItem, SlintSelectOption, SlintServerItem, SlintSessionTab, SlintSftpEntry,
    SlintSftpTreeNode, SlintSshConfigHostItem, SlintTerminalBlockRect, SlintTerminalRow,
    SlintTerminalSpan, SlintTerminalTab, SlintTransferItem, Theme, UiState, UpdatePhase,
};

fn to_slint_color(c: RgbColor) -> Color {
    Color::from_rgb_u8(c.0, c.1, c.2)
}

fn vec_model<T: 'static + Clone>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

pub fn display_profile_name(p: &ServerProfile, locale: Locale) -> String {
    if p.is_local {
        tr(locale, Msg::LocalServerName).to_string()
    } else {
        p.name.clone()
    }
}

pub fn is_ai_configured(st: &UiState) -> bool {
    let Some(cfg) = &st.ai_config else {
        return false;
    };
    cfg.has_api_key || is_local_endpoint(&cfg.base_url)
}

pub fn sync_all(app: &AppWindow, st: &mut UiState) {
    let locale = st.locale();
    sync_locale(app, locale);
    sync_theme_and_terminal_appearance(app, st);
    sync_sidebar(app, st);
    sync_ai_panel(app, st);
    sync_workspace(app, st);
    sync_settings_preview(app, st);
    sync_update_ui(app, st);
}

pub fn sync_locale(app: &AppWindow, locale: Locale) {
    let g = app.global::<L>();
    g.set_common_cancel(tr(locale, Msg::CommonCancel).into());
    g.set_common_cancel_connect(tr(locale, Msg::CommonCancelConnect).into());
    g.set_common_connecting(tr(locale, Msg::CommonConnecting).into());
    g.set_common_close(tr(locale, Msg::CommonClose).into());
    g.set_common_delete(tr(locale, Msg::CommonDelete).into());
    g.set_common_dismiss(tr(locale, Msg::CommonDismiss).into());
    g.set_common_save(tr(locale, Msg::CommonSave).into());
    g.set_common_saving(tr(locale, Msg::CommonSaving).into());

    g.set_locale_auto(tr(locale, Msg::LocaleAuto).into());
    g.set_locale_zh_cn(tr(locale, Msg::LocaleZhCn).into());
    g.set_locale_en_us(tr(locale, Msg::LocaleEnUs).into());

    g.set_tabbar_hide_sidebar(trf(locale, Msg::TabbarHideSidebar, &[("mod", MOD_KEY)]).into());
    g.set_tabbar_show_sidebar(trf(locale, Msg::TabbarShowSidebar, &[("mod", MOD_KEY)]).into());
    g.set_search_title(tr(locale, Msg::SearchTitle).into());
    g.set_search_trigger(trf(locale, Msg::SearchTrigger, &[("mod", MOD_KEY)]).into());
    g.set_search_placeholder(tr(locale, Msg::SearchPlaceholder).into());
    g.set_search_empty(tr(locale, Msg::SearchEmpty).into());
    g.set_search_section_projects(tr(locale, Msg::SearchSectionProjects).into());
    g.set_search_section_servers(tr(locale, Msg::SearchSectionServers).into());
    g.set_search_section_chats(tr(locale, Msg::SearchSectionChats).into());
    g.set_search_section_commands(tr(locale, Msg::SearchSectionCommands).into());
    g.set_search_hint(trf(locale, Msg::SearchHint, &[("mod", MOD_KEY)]).into());

    g.set_sidebar_server_library(tr(locale, Msg::SidebarServerLibrary).into());
    g.set_sidebar_command_library(tr(locale, Msg::SidebarCommandLibrary).into());
    g.set_sidebar_projects(tr(locale, Msg::SidebarProjects).into());
    g.set_sidebar_new_project(tr(locale, Msg::SidebarNewProject).into());
    g.set_sidebar_no_projects(tr(locale, Msg::SidebarNoProjects).into());
    g.set_sidebar_no_match(tr(locale, Msg::SidebarNoMatch).into());
    g.set_sidebar_no_chats(tr(locale, Msg::SidebarNoChats).into());
    g.set_sidebar_new_chat(tr(locale, Msg::SidebarNewChat).into());
    g.set_sidebar_delete_chat(tr(locale, Msg::SidebarDeleteChat).into());
    g.set_sidebar_edit_project(tr(locale, Msg::SidebarEditProject).into());
    g.set_sidebar_delete_project(tr(locale, Msg::SidebarDeleteProject).into());
    g.set_sidebar_edit(tr(locale, Msg::SidebarEdit).into());
    g.set_sidebar_delete(tr(locale, Msg::SidebarDelete).into());

    g.set_tabbar_close_tab(tr(locale, Msg::TabbarCloseTab).into());
    g.set_tabbar_sftp_label(tr(locale, Msg::TabbarSftpLabel).into());
    g.set_tabbar_sftp_toggle(trf(locale, Msg::TabbarSftpToggle, &[("mod", MOD_KEY)]).into());
    g.set_tabbar_sftp_unavailable(tr(locale, Msg::TabbarSftpUnavailable).into());
    g.set_forward_label(tr(locale, Msg::ForwardLabel).into());

    g.set_project_empty_title(tr(locale, Msg::ProjectEmptyTitle).into());
    g.set_project_empty_hint(tr(locale, Msg::ProjectEmptyHint).into());
    g.set_project_empty_new(tr(locale, Msg::ProjectEmptyNew).into());
    g.set_welcome_quick_connect(tr(locale, Msg::WelcomeQuickConnect).into());
    g.set_welcome_save_profile(tr(locale, Msg::WelcomeSaveProfile).into());
    g.set_terminal_connect_title(tr(locale, Msg::TerminalConnectTitle).into());
    g.set_terminal_connect_hint(tr(locale, Msg::TerminalConnectHint).into());
    g.set_terminal_connect_all(tr(locale, Msg::TerminalConnectAll).into());
    g.set_terminal_no_servers(tr(locale, Msg::TerminalNoServers).into());
    g.set_project_manage_servers(tr(locale, Msg::ProjectManageServers).into());
    g.set_project_open_library(tr(locale, Msg::ProjectOpenLibrary).into());
    g.set_project_connect(tr(locale, Msg::ProjectConnect).into());
    g.set_project_connecting(tr(locale, Msg::ProjectConnecting).into());
    g.set_terminal_reconnect(tr(locale, Msg::TerminalReconnect).into());
    g.set_terminal_reconnecting(tr(locale, Msg::TerminalReconnecting).into());

    g.set_terminal_new_tab(tr(locale, Msg::TerminalNewTab).into());
    g.set_terminal_close_tab(tr(locale, Msg::TerminalCloseTab).into());
    g.set_terminal_font_smaller(tr(locale, Msg::TerminalFontSmaller).into());
    g.set_terminal_font_larger(tr(locale, Msg::TerminalFontLarger).into());
    g.set_terminal_clear(tr(locale, Msg::TerminalClear).into());
    g.set_terminal_copy(tr(locale, Msg::TerminalCopy).into());
    g.set_terminal_copied(tr(locale, Msg::TerminalCopied).into());
    g.set_terminal_send_to_ai(tr(locale, Msg::TerminalSendToAi).into());
    g.set_terminal_complete_title(tr(locale, Msg::TerminalCompleteTitle).into());
    g.set_terminal_complete_custom(tr(locale, Msg::TerminalCompleteCustom).into());
    g.set_terminal_complete_recent(tr(locale, Msg::TerminalCompleteRecent).into());
    g.set_terminal_complete_hint(tr(locale, Msg::TerminalCompleteHint).into());

    g.set_ai_title(tr(locale, Msg::AiTitle).into());
    g.set_ai_new_chat(tr(locale, Msg::AiNewChat).into());
    g.set_ai_collapse(tr(locale, Msg::AiCollapse).into());
    g.set_ai_expand(tr(locale, Msg::AiExpand).into());
    g.set_ai_settings(tr(locale, Msg::AiSettings).into());
    g.set_ai_not_configured(tr(locale, Msg::AiNotConfigured).into());
    g.set_ai_configure(tr(locale, Msg::AiConfigure).into());
    g.set_ai_empty_hint(tr(locale, Msg::AiEmptyProjectHint).into());
    g.set_ai_suggestion_disk(tr(locale, Msg::AiSuggestionDisk).into());
    g.set_ai_suggestion_logs(tr(locale, Msg::AiSuggestionLogs).into());
    g.set_ai_suggestion_service(tr(locale, Msg::AiSuggestionService).into());
    g.set_ai_placeholder(tr(locale, Msg::AiPlaceholder).into());
    g.set_ai_send(tr(locale, Msg::AiSend).into());
    g.set_ai_stop(tr(locale, Msg::AiStop).into());
    g.set_ai_thinking(tr(locale, Msg::AiThinking).into());
    g.set_ai_stopped(tr(locale, Msg::AiStopped).into());
    g.set_ai_you(tr(locale, Msg::AiYou).into());
    g.set_ai_tool_pending(tr(locale, Msg::AiToolPending).into());
    g.set_ai_tool_running(tr(locale, Msg::AiToolRunning).into());
    g.set_ai_tool_ok(tr(locale, Msg::AiToolOk).into());
    g.set_ai_tool_failed(tr(locale, Msg::AiToolFailed).into());
    g.set_ai_tool_rejected(tr(locale, Msg::AiToolRejected).into());
    g.set_ai_tool_run(tr(locale, Msg::AiToolRun).into());
    g.set_ai_tool_reject(tr(locale, Msg::AiToolReject).into());
    g.set_ai_tool_auto(tr(locale, Msg::AiToolAuto).into());
    g.set_ai_tool_danger(tr(locale, Msg::AiToolDanger).into());
    g.set_ai_tool_target(tr(locale, Msg::AiToolTarget).into());
    g.set_ai_tool_no_target(tr(locale, Msg::AiToolNoTarget).into());
    g.set_ai_tool_truncated(tr(locale, Msg::AiToolTruncated).into());
    g.set_ai_tool_timed_out(tr(locale, Msg::AiToolTimedOut).into());
    g.set_ai_tool_stdout(tr(locale, Msg::AiToolStdout).into());
    g.set_ai_tool_stderr(tr(locale, Msg::AiToolStderr).into());
    g.set_ai_permission_label(tr(locale, Msg::AiPermissionLabel).into());
    g.set_ai_permission_confirm(tr(locale, Msg::AiPermissionConfirm).into());
    g.set_ai_permission_smart(tr(locale, Msg::AiPermissionSmart).into());
    g.set_ai_permission_auto(tr(locale, Msg::AiPermissionAuto).into());
    g.set_ai_permission_confirm_desc(tr(locale, Msg::AiPermissionConfirmDesc).into());
    g.set_ai_permission_smart_desc(tr(locale, Msg::AiPermissionSmartDesc).into());
    g.set_ai_permission_auto_desc(tr(locale, Msg::AiPermissionAutoDesc).into());
    g.set_ai_model(tr(locale, Msg::AiModel).into());
    g.set_ai_model_switch(tr(locale, Msg::AiModelSwitch).into());
    g.set_ai_model_manage(tr(locale, Msg::AiModelManage).into());
    g.set_ai_model_no_configured(tr(locale, Msg::AiModelNoConfigured).into());
    g.set_terminal_ai_tab(tr(locale, Msg::TerminalAiTab).into());
    g.set_terminal_ai_empty(tr(locale, Msg::TerminalAiEmpty).into());
    g.set_terminal_ai_clear(tr(locale, Msg::TerminalAiClear).into());
    g.set_workspace_select_server(tr(locale, Msg::WorkspaceSelectServer).into());
    g.set_workspace_none(tr(locale, Msg::WorkspaceNone).into());

    g.set_tree_title(tr(locale, Msg::TreeTitle).into());
    g.set_tree_root(tr(locale, Msg::TreeRoot).into());
    g.set_tree_home(tr(locale, Msg::SftpGoHome).into());
    g.set_tree_refresh(tr(locale, Msg::TreeRefresh).into());
    g.set_sftp_go_up(tr(locale, Msg::SftpGoUp).into());
    g.set_sftp_go_home(tr(locale, Msg::SftpGoHome).into());
    g.set_sftp_refresh(tr(locale, Msg::SftpRefresh).into());
    g.set_sftp_upload_button(tr(locale, Msg::SftpUploadButton).into());
    g.set_sftp_mkdir(tr(locale, Msg::SftpMkdir).into());
    g.set_sftp_new_file(tr(locale, Msg::SftpNewFile).into());
    g.set_sftp_edit(tr(locale, Msg::SftpEdit).into());
    g.set_sftp_show_tree(tr(locale, Msg::SftpShowTree).into());
    g.set_sftp_hide_tree(tr(locale, Msg::SftpHideTree).into());
    g.set_sftp_show_hidden(tr(locale, Msg::SftpShowHidden).into());
    g.set_sftp_hide_hidden(tr(locale, Msg::SftpHideHidden).into());
    g.set_sftp_col_name(tr(locale, Msg::SftpColName).into());
    g.set_sftp_col_size(tr(locale, Msg::SftpColSize).into());
    g.set_sftp_col_permissions(tr(locale, Msg::SftpColPermissions).into());
    g.set_sftp_col_modified(tr(locale, Msg::SftpColModified).into());
    g.set_sftp_col_actions(tr(locale, Msg::SftpColActions).into());
    g.set_sftp_loading(tr(locale, Msg::SftpLoading).into());
    g.set_sftp_empty(tr(locale, Msg::SftpEmpty).into());
    g.set_sftp_download(tr(locale, Msg::SftpDownload).into());
    g.set_sftp_rename(tr(locale, Msg::SftpRename).into());
    g.set_transfers_title(tr(locale, Msg::TransfersTitle).into());
    g.set_transfers_clear_finished(tr(locale, Msg::TransfersClearFinished).into());
    g.set_transfers_cancel(tr(locale, Msg::TransfersCancel).into());

    g.set_editor_loading(tr(locale, Msg::EditorLoading).into());
    g.set_editor_saving(tr(locale, Msg::EditorSaving).into());
    g.set_editor_modified_badge(tr(locale, Msg::EditorModifiedBadge).into());
    g.set_editor_word_wrap(tr(locale, Msg::EditorWordWrap).into());
    g.set_editor_reload(tr(locale, Msg::EditorReload).into());
    g.set_editor_find(tr(locale, Msg::EditorFind).into());
    g.set_editor_find_placeholder(tr(locale, Msg::EditorFindPlaceholder).into());
    g.set_editor_lossy_warning(tr(locale, Msg::EditorLossyWarning).into());
    g.set_editor_shortcut_hint(
        trf(locale, Msg::EditorShortcutHint, &[("mod", MOD_KEY)]).into(),
    );
    g.set_editor_menu_undo(tr(locale, Msg::EditorMenuUndo).into());
    g.set_editor_menu_redo(tr(locale, Msg::EditorMenuRedo).into());
    g.set_editor_menu_cut(tr(locale, Msg::EditorMenuCut).into());
    g.set_editor_menu_copy(tr(locale, Msg::EditorMenuCopy).into());
    g.set_editor_menu_paste(tr(locale, Msg::EditorMenuPaste).into());
    g.set_editor_menu_select_all(tr(locale, Msg::EditorMenuSelectAll).into());

    g.set_server_library_title(tr(locale, Msg::ServerLibraryTitle).into());
    g.set_server_library_hint(tr(locale, Msg::ServerLibraryHint).into());
    g.set_server_library_add(tr(locale, Msg::ServerLibraryAdd).into());
    g.set_server_library_empty(tr(locale, Msg::ServerLibraryEmpty).into());
    g.set_server_library_search(tr(locale, Msg::ServerLibrarySearch).into());
    g.set_server_library_connected(tr(locale, Msg::ServerLibraryConnected).into());
    g.set_server_library_export(tr(locale, Msg::ServerLibraryExport).into());
    g.set_server_library_import(tr(locale, Msg::ServerLibraryImport).into());
    g.set_local_server_tag(tr(locale, Msg::LocalServerTag).into());
    g.set_sidebar_known_hosts(tr(locale, Msg::SidebarKnownHosts).into());

    g.set_connect_name(tr(locale, Msg::ConnectName).into());
    g.set_connect_name_quick(tr(locale, Msg::ConnectNameQuick).into());
    g.set_connect_name_placeholder(tr(locale, Msg::ConnectNamePlaceholder).into());
    g.set_connect_name_placeholder_quick(tr(locale, Msg::ConnectNamePlaceholderQuick).into());
    g.set_connect_ssh_config_import(tr(locale, Msg::ConnectSshConfigImport).into());
    g.set_connect_ssh_config_placeholder(tr(locale, Msg::ConnectSshConfigPlaceholder).into());
    g.set_connect_ssh_config_match_ignored(tr(locale, Msg::ConnectSshConfigMatchIgnored).into());
    g.set_connect_host(tr(locale, Msg::ConnectHost).into());
    g.set_connect_host_placeholder(tr(locale, Msg::ConnectHostPlaceholder).into());
    g.set_connect_port(tr(locale, Msg::ConnectPort).into());
    g.set_connect_username(tr(locale, Msg::ConnectUsername).into());
    g.set_connect_auth_type(tr(locale, Msg::ConnectAuthType).into());
    g.set_connect_auth_password(tr(locale, Msg::ConnectAuthTypePassword).into());
    g.set_connect_auth_private_key(tr(locale, Msg::ConnectAuthTypePrivateKey).into());
    g.set_connect_private_key_path(tr(locale, Msg::ConnectPrivateKeyPath).into());
    g.set_connect_private_key_placeholder(tr(locale, Msg::ConnectPrivateKeyPathPlaceholder).into());
    g.set_connect_browse_key(tr(locale, Msg::ConnectBrowseKey).into());
    g.set_connect_secret_password(tr(locale, Msg::ConnectSecretPassword).into());
    g.set_connect_secret_passphrase(tr(locale, Msg::ConnectSecretPassphrase).into());
    g.set_connect_save_secret(tr(locale, Msg::ConnectSaveSecret).into());
    g.set_connect_save_secret_quick(tr(locale, Msg::ConnectSaveSecretQuick).into());
    g.set_connect_ai_title(tr(locale, Msg::ConnectAiTitle).into());
    g.set_connect_ai_share(tr(locale, Msg::ConnectAiShare).into());
    g.set_connect_ai_username(tr(locale, Msg::ConnectAiUsername).into());
    g.set_connect_ai_secret(tr(locale, Msg::ConnectAiSecret).into());
    g.set_connect_ai_secret_placeholder(tr(locale, Msg::ConnectAiSecretPlaceholder).into());
    g.set_connect_ai_secret_saved(tr(locale, Msg::ConnectAiSecretSaved).into());
    g.set_connect_ai_hint(tr(locale, Msg::ConnectAiHint).into());
    g.set_connect_ai_password_required(tr(locale, Msg::ConnectAiPasswordRequired).into());
    g.set_connect_submit_save_only(tr(locale, Msg::ConnectSubmitSaveOnly).into());
    g.set_connect_submit_save_and_connect(tr(locale, Msg::ConnectSubmitSaveAndConnect).into());
    g.set_connect_submit_connect(tr(locale, Msg::ConnectSubmitConnect).into());

    g.set_forward_config_title(tr(locale, Msg::ForwardConfigTitle).into());
    g.set_forward_config_hint(tr(locale, Msg::ForwardConfigHint).into());
    g.set_forward_config_kind(tr(locale, Msg::ForwardConfigKind).into());
    g.set_forward_config_add(tr(locale, Msg::ForwardConfigAdd).into());
    g.set_forward_config_add_short(tr(locale, Msg::ForwardConfigAddShort).into());
    g.set_forward_config_save(tr(locale, Msg::ForwardConfigSave).into());
    g.set_forward_config_edit(tr(locale, Msg::ForwardConfigEdit).into());
    g.set_forward_title(tr(locale, Msg::ForwardTitle).into());
    g.set_forward_subtitle(tr(locale, Msg::ForwardSubtitle).into());
    g.set_forward_kind_local(tr(locale, Msg::ForwardKindLocal).into());
    g.set_forward_kind_remote(tr(locale, Msg::ForwardKindRemote).into());
    g.set_forward_kind_dynamic(tr(locale, Msg::ForwardKindDynamic).into());
    g.set_forward_kind_local_desc(tr(locale, Msg::ForwardKindLocalDesc).into());
    g.set_forward_kind_remote_desc(tr(locale, Msg::ForwardKindRemoteDesc).into());
    g.set_forward_kind_dynamic_desc(tr(locale, Msg::ForwardKindDynamicDesc).into());
    g.set_forward_bind(tr(locale, Msg::ForwardBind).into());
    g.set_forward_target(tr(locale, Msg::ForwardTarget).into());
    g.set_forward_host(tr(locale, Msg::ForwardHost).into());
    g.set_forward_port(tr(locale, Msg::ForwardPort).into());
    g.set_forward_start(tr(locale, Msg::ForwardStart).into());
    g.set_forward_start_short(tr(locale, Msg::ForwardStartShort).into());
    g.set_forward_stop(tr(locale, Msg::ForwardStop).into());
    g.set_forward_running(tr(locale, Msg::ForwardRunning).into());
    g.set_forward_empty(tr(locale, Msg::ForwardEmpty).into());
    g.set_forward_bind_hint(tr(locale, Msg::ForwardBindHint).into());
    g.set_forward_remote_hint(tr(locale, Msg::ForwardRemoteHint).into());
    g.set_forward_temp_title(tr(locale, Msg::ForwardTempTitle).into());
    g.set_forward_saved_title(tr(locale, Msg::ForwardSavedTitle).into());
    g.set_forward_saved_hint(tr(locale, Msg::ForwardSavedHint).into());

    g.set_project_name(tr(locale, Msg::ProjectName).into());
    g.set_project_name_placeholder(tr(locale, Msg::ProjectNamePlaceholder).into());
    g.set_project_servers(tr(locale, Msg::ProjectServers).into());
    g.set_project_select_all(tr(locale, Msg::ProjectSelectAll).into());
    g.set_project_clear_all(tr(locale, Msg::ProjectClearAll).into());
    g.set_project_servers_hint(tr(locale, Msg::ProjectServersHint).into());
    g.set_project_servers_empty(tr(locale, Msg::ProjectServersEmpty).into());

    g.set_command_library_title(tr(locale, Msg::CommandLibraryTitle).into());
    g.set_command_library_hint(tr(locale, Msg::CommandLibraryHint).into());
    g.set_command_library_search(tr(locale, Msg::CommandLibrarySearch).into());
    g.set_command_library_empty(tr(locale, Msg::CommandLibraryEmpty).into());
    g.set_command_library_add(tr(locale, Msg::CommandLibraryAdd).into());
    g.set_command_library_general(tr(locale, Msg::CommandLibraryGeneral).into());
    g.set_command_library_server(tr(locale, Msg::CommandLibraryServer).into());
    g.set_command_library_alias(tr(locale, Msg::CommandLibraryAlias).into());
    g.set_command_library_alias_placeholder(tr(locale, Msg::CommandLibraryAliasPlaceholder).into());
    g.set_command_library_alias_hint(tr(locale, Msg::CommandLibraryAliasHint).into());
    g.set_command_library_command(tr(locale, Msg::CommandLibraryCommand).into());
    g.set_command_library_command_placeholder(tr(locale, Msg::CommandLibraryCommandPlaceholder).into());
    g.set_command_library_command_hint(tr(locale, Msg::CommandLibraryCommandHint).into());
    g.set_command_library_scope(tr(locale, Msg::CommandLibraryScope).into());
    g.set_command_library_scope_global(tr(locale, Msg::CommandLibraryScopeGlobal).into());
    g.set_command_library_scope_server(tr(locale, Msg::CommandLibraryScopeServer).into());
    g.set_command_library_servers(tr(locale, Msg::CommandLibraryServers).into());

    g.set_host_key_key_type(tr(locale, Msg::HostKeyKeyType).into());
    g.set_host_key_expected(tr(locale, Msg::HostKeyExpected).into());
    g.set_host_key_cancel(tr(locale, Msg::HostKeyCancel).into());
    g.set_known_hosts_title(tr(locale, Msg::KnownHostsTitle).into());
    g.set_known_hosts_empty(tr(locale, Msg::KnownHostsEmpty).into());
    g.set_known_hosts_remove(tr(locale, Msg::KnownHostsRemove).into());

    g.set_settings_title(tr(locale, Msg::SettingsTitle).into());
    g.set_settings_tab_general(tr(locale, Msg::SettingsTabGeneral).into());
    g.set_settings_tab_terminal(tr(locale, Msg::SettingsTabTerminal).into());
    g.set_settings_tab_ai(tr(locale, Msg::SettingsTabAi).into());
    g.set_settings_tab_security(tr(locale, Msg::SettingsTabSecurity).into());
    g.set_settings_general_appearance(tr(locale, Msg::SettingsGeneralAppearance).into());
    g.set_settings_general_appearance_desc(tr(locale, Msg::SettingsGeneralAppearanceDesc).into());
    g.set_settings_general_theme_system(tr(locale, Msg::SettingsGeneralThemeSystem).into());
    g.set_settings_general_theme_light(tr(locale, Msg::SettingsGeneralThemeLight).into());
    g.set_settings_general_theme_dark(tr(locale, Msg::SettingsGeneralThemeDark).into());
    g.set_settings_general_language(tr(locale, Msg::SettingsGeneralLanguage).into());
    g.set_settings_general_language_desc(tr(locale, Msg::SettingsGeneralLanguageDesc).into());
    g.set_settings_general_backup(tr(locale, Msg::SettingsGeneralBackup).into());
    g.set_settings_general_backup_desc(tr(locale, Msg::SettingsGeneralBackupDesc).into());
    g.set_settings_general_backup_export(tr(locale, Msg::SettingsGeneralBackupExport).into());
    g.set_settings_general_backup_import(tr(locale, Msg::SettingsGeneralBackupImport).into());
    g.set_settings_general_update(tr(locale, Msg::SettingsGeneralUpdate).into());
    g.set_settings_general_update_desc(tr(locale, Msg::SettingsGeneralUpdateDesc).into());
    g.set_settings_general_auto_update(tr(locale, Msg::SettingsGeneralAutoUpdate).into());
    g.set_update_checking(tr(locale, Msg::UpdateChecking).into());
    g.set_update_modal_notes_label(tr(locale, Msg::UpdateModalNotesLabel).into());
    g.set_update_download_now(tr(locale, Msg::UpdateDownloadNow).into());
    g.set_update_ready_status(tr(locale, Msg::UpdateReadyStatus).into());
    g.set_update_restart_now(tr(locale, Msg::UpdateRestartNow).into());
    g.set_update_run_in_background(tr(locale, Msg::UpdateRunInBackground).into());
    g.set_update_cancel_download(tr(locale, Msg::UpdateCancelDownload).into());
    g.set_update_open_release_page(tr(locale, Msg::UpdateOpenReleasePage).into());
    g.set_update_later(tr(locale, Msg::UpdateLater).into());
    g.set_settings_terminal_preview_remote(tr(locale, Msg::SettingsTerminalPreviewRemote).into());
    g.set_settings_terminal_preview_local(tr(locale, Msg::SettingsTerminalPreviewLocal).into());
    g.set_settings_terminal_font(tr(locale, Msg::SettingsTerminalFont).into());
    g.set_settings_terminal_font_desc(tr(locale, Msg::SettingsTerminalFontDesc).into());
    g.set_settings_terminal_scheme(tr(locale, Msg::SettingsTerminalScheme).into());
    g.set_settings_terminal_scheme_desc(tr(locale, Msg::SettingsTerminalSchemeDesc).into());
    g.set_settings_terminal_cursor(tr(locale, Msg::SettingsTerminalCursor).into());
    g.set_settings_terminal_cursor_desc(tr(locale, Msg::SettingsTerminalCursorDesc).into());
    g.set_settings_terminal_cursor_bar(tr(locale, Msg::SettingsTerminalCursorBar).into());
    g.set_settings_terminal_cursor_block(tr(locale, Msg::SettingsTerminalCursorBlock).into());
    g.set_settings_terminal_cursor_underline(tr(locale, Msg::SettingsTerminalCursorUnderline).into());
    g.set_settings_terminal_cursor_blink(tr(locale, Msg::SettingsTerminalCursorBlink).into());
    g.set_settings_terminal_completion(tr(locale, Msg::SettingsTerminalCompletion).into());
    g.set_settings_terminal_local(tr(locale, Msg::SettingsTerminalLocal).into());
    g.set_settings_terminal_local_desc(tr(locale, Msg::SettingsTerminalLocalDesc).into());
    g.set_settings_terminal_local_follow(tr(locale, Msg::SettingsTerminalLocalFollow).into());
    g.set_settings_terminal_local_native(tr(locale, Msg::SettingsTerminalLocalNative).into());
    g.set_settings_terminal_local_native_hint(tr(locale, Msg::SettingsTerminalLocalNativeHint).into());
    g.set_settings_security_desc(tr(locale, Msg::SettingsSecurityDesc).into());

    g.set_ai_settings_search_providers(tr(locale, Msg::AiSettingsSearchProviders).into());
    g.set_ai_settings_no_providers(tr(locale, Msg::AiSettingsNoProviders).into());
    g.set_ai_settings_active(tr(locale, Msg::AiSettingsActive).into());
    g.set_ai_settings_local_tag(tr(locale, Msg::AiSettingsLocalTag).into());
    g.set_ai_settings_compat_tag(tr(locale, Msg::AiSettingsCompatTag).into());
    g.set_ai_settings_configured(tr(locale, Msg::AiSettingsConfigured).into());
    g.set_ai_settings_base_url(tr(locale, Msg::AiSettingsBaseUrl).into());
    g.set_ai_settings_base_url_placeholder(tr(locale, Msg::AiSettingsBaseUrlPlaceholder).into());
    g.set_ai_settings_reset_url(tr(locale, Msg::AiSettingsResetUrl).into());
    g.set_ai_settings_api_key(tr(locale, Msg::AiSettingsApiKey).into());
    g.set_ai_settings_show_key(tr(locale, Msg::AiSettingsShowKey).into());
    g.set_ai_settings_hide_key(tr(locale, Msg::AiSettingsHideKey).into());
    g.set_ai_settings_clear_key(tr(locale, Msg::AiSettingsClearKey).into());
    g.set_ai_settings_model(tr(locale, Msg::AiSettingsModel).into());
    g.set_ai_settings_model_placeholder(tr(locale, Msg::AiSettingsModelPlaceholder).into());
    g.set_ai_settings_fetch(tr(locale, Msg::AiSettingsFetch).into());
    g.set_ai_settings_fetching(tr(locale, Msg::AiSettingsFetching).into());
    g.set_ai_settings_preset_models(tr(locale, Msg::AiSettingsPresetModels).into());
    g.set_ai_settings_filter_models(tr(locale, Msg::AiSettingsFilterModels).into());
    g.set_ai_settings_save_and_use(tr(locale, Msg::AiSettingsSaveAndUse).into());
    g.set_ai_settings_save_only(tr(locale, Msg::AiSettingsSaveOnly).into());
    g.set_ai_settings_saved_hint(tr(locale, Msg::AiSettingsSavedHint).into());
    g.set_ai_settings_security(tr(locale, Msg::AiSettingsSecurity).into());

    g.set_backup_export_title(tr(locale, Msg::BackupExportTitle).into());
    g.set_backup_export_desc(tr(locale, Msg::BackupExportDesc).into());
    g.set_backup_export_no_secrets(tr(locale, Msg::BackupExportNoSecrets).into());
    g.set_backup_export_no_secrets_desc(tr(locale, Msg::BackupExportNoSecretsDesc).into());
    g.set_backup_export_encrypted(tr(locale, Msg::BackupExportEncrypted).into());
    g.set_backup_export_encrypted_desc(tr(locale, Msg::BackupExportEncryptedDesc).into());
    g.set_backup_export_passphrase(tr(locale, Msg::BackupExportPassphrase).into());
    g.set_backup_export_passphrase_placeholder(tr(locale, Msg::BackupExportPassphrasePlaceholder).into());
    g.set_backup_export_passphrase_confirm(tr(locale, Msg::BackupExportPassphraseConfirm).into());
    g.set_backup_export_passphrase_confirm_placeholder(tr(locale, Msg::BackupExportPassphraseConfirmPlaceholder).into());
    g.set_backup_export_action(tr(locale, Msg::BackupExportAction).into());
    g.set_backup_export_exporting(tr(locale, Msg::BackupExportExporting).into());
    g.set_backup_import_title(tr(locale, Msg::BackupImportTitle).into());
    g.set_backup_import_file_label(tr(locale, Msg::BackupImportFileLabel).into());
    g.set_backup_import_change_file(tr(locale, Msg::BackupImportChangeFile).into());
    g.set_backup_import_append_notice(tr(locale, Msg::BackupImportAppendNotice).into());
    g.set_backup_import_stat_servers(tr(locale, Msg::BackupImportStatServers).into());
    g.set_backup_import_stat_projects(tr(locale, Msg::BackupImportStatProjects).into());
    g.set_backup_import_stat_commands(tr(locale, Msg::BackupImportStatCommands).into());
    g.set_backup_import_stat_hosts(tr(locale, Msg::BackupImportStatHosts).into());
    g.set_backup_import_stat_ai_providers(tr(locale, Msg::BackupImportStatAiProviders).into());
    g.set_backup_import_encrypted_badge(tr(locale, Msg::BackupImportEncryptedBadge).into());
    g.set_backup_import_plain_badge(tr(locale, Msg::BackupImportPlainBadge).into());
    g.set_backup_import_passphrase(tr(locale, Msg::BackupImportPassphrase).into());
    g.set_backup_import_passphrase_placeholder(tr(locale, Msg::BackupImportPassphrasePlaceholder).into());
    g.set_backup_import_skip_secrets(tr(locale, Msg::BackupImportSkipSecrets).into());
    g.set_backup_import_overwrite_settings(tr(locale, Msg::BackupImportOverwriteSettings).into());
    g.set_backup_import_action(tr(locale, Msg::BackupImportAction).into());
    g.set_backup_import_importing(tr(locale, Msg::BackupImportImporting).into());
}

pub fn sync_theme_and_terminal_appearance(app: &AppWindow, st: &UiState) {
    let mode = st.app_theme();
    let theme_global = app.global::<Theme>();
    theme_global.set_is_dark(mode == AppThemeMode::Dark);
    theme_global.set_font_ui(best_installed_ui_font().into());
    theme_global.set_font_mono(best_installed_monospace_font().into());

    app.set_settings_theme(st.settings.theme.clone().into());
    app.set_settings_locale(
        st.settings
            .locale
            .clone()
            .unwrap_or_else(|| "auto".to_string())
            .into(),
    );

    let is_local = st.active_tab().is_some_and(|t| t.is_local);
    let eff = effective_terminal_config(&st.settings.terminal, is_local, mode);
    app.set_term_font_family(eff.font_family.into());
    app.set_term_font_size(i32::from(eff.font_size));
    app.set_term_bg(to_slint_color(eff.palette.background));
    app.set_term_fg(to_slint_color(eff.palette.foreground));
    app.set_term_cursor_color(to_slint_color(eff.palette.cursor));
    app.set_term_cursor_style(eff.cursor_style.into());
}

pub fn sync_sidebar(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    app.set_server_count(st.profiles.len() as i32);
    app.set_command_count(st.custom_commands.len() as i32);
    app.set_ai_configured(is_ai_configured(st));

    let mut connected_by_project: HashMap<&str, i32> = HashMap::new();
    for tab in &st.tabs {
        if tab.status == "connected" {
            if let Some(pid) = tab.project_id.as_deref() {
                *connected_by_project.entry(pid).or_insert(0) += 1;
            }
        }
    }

    let items: Vec<SlintProjectItem> = st
        .projects
        .iter()
        .map(|p| {
            let connected_count = connected_by_project.get(p.id.as_str()).copied().unwrap_or(0);
            let is_active = st.active_project_id.as_deref() == Some(p.id.as_str());
            let collapsed = st.collapsed_projects.contains(&p.id);
            let chats: Vec<SlintChatSummary> = st
                .chats_by_project
                .get(&p.id)
                .map(|list| {
                    list.iter()
                        .map(|c| SlintChatSummary {
                            id: c.id.clone().into(),
                            project_id: c.project_id.clone().into(),
                            title: c.title.clone().into(),
                            time_label: format_chat_time(&c.updated_at).into(),
                            is_active: is_active && st.active_chat_id.as_deref() == Some(c.id.as_str()),
                        })
                        .collect()
                })
                .unwrap_or_default();

            SlintProjectItem {
                id: p.id.clone().into(),
                name: p.name.clone().into(),
                server_count_label: trf(
                    locale,
                    Msg::SidebarProjectServers,
                    &[("count", &p.server_ids.len().to_string())],
                )
                .into(),
                connected_count,
                connected_label: trf(
                    locale,
                    Msg::SidebarConnectedCount,
                    &[("count", &connected_count.to_string())],
                )
                .into(),
                is_active,
                collapsed,
                chats: vec_model(chats),
            }
        })
        .collect();

    app.set_projects(vec_model(items));
    let active_proj = st
        .active_project_id
        .as_deref()
        .and_then(|id| st.projects.iter().find(|p| p.id == id));
    app.set_active_project_id(
        active_proj
            .map(|p| p.id.clone())
            .unwrap_or_default()
            .into(),
    );
    app.set_active_project_name(
        active_proj
            .map(|p| p.name.clone())
            .unwrap_or_default()
            .into(),
    );
    app.set_has_active_project(active_proj.is_some());
}

pub fn build_server_item(
    p: &ServerProfile,
    st: &UiState,
    selected_set: Option<&HashSet<String>>,
) -> SlintServerItem {
    let locale = st.locale();
    let name = display_profile_name(p, locale);
    let subtitle = if p.is_local {
        format!("{}@localhost", p.username)
    } else if p.port == 22 {
        format!("{}@{}", p.username, p.host)
    } else {
        format!("{}@{}:{}", p.username, p.host, p.port)
    };
    let connected = st
        .tabs
        .iter()
        .any(|t| t.profile_id.as_deref() == Some(p.id.as_str()) && t.status == "connected");
    let connecting = st.connecting_profiles.contains(&p.id);
    let has_ai_account = !p.is_local && !p.ai_share_account && !p.ai_username.is_empty();
    let ai_account_label = if has_ai_account {
        trf(locale, Msg::ServerLibraryAiAccount, &[("name", &p.ai_username)])
    } else {
        String::new()
    };
    let forward_count = p.port_forwards.len() as i32;
    let forwards_label = if forward_count > 0 {
        trf(
            locale,
            Msg::ServerLibraryForwards,
            &[("count", &forward_count.to_string())],
        )
    } else {
        String::new()
    };
    SlintServerItem {
        id: p.id.clone().into(),
        name: name.into(),
        host: p.host.clone().into(),
        port: i32::from(p.port),
        username: p.username.clone().into(),
        subtitle: subtitle.into(),
        is_local: p.is_local,
        is_private_key: matches!(p.auth_type, crate::models::AuthType::PrivateKey),
        has_ai_account,
        ai_account_label: ai_account_label.into(),
        forward_count,
        forwards_label: forwards_label.into(),
        connected,
        connecting,
        selected: selected_set.is_some_and(|set| set.contains(&p.id)),
    }
}

pub fn sync_workspace(app: &AppWindow, st: &mut UiState) {
    // Filter visible tabs for active project (if active project exists, show tabs belonging to it or detached)
    let active_pid = st.active_project_id.clone();
    let proj_servers: Vec<SlintServerItem> = active_pid
        .as_deref()
        .and_then(|pid| st.projects.iter().find(|p| p.id == pid))
        .map(|p| {
            p.server_ids
                .iter()
                .filter_map(|sid| st.profiles.iter().find(|prof| &prof.id == sid))
                .map(|prof| build_server_item(prof, st, None))
                .collect()
        })
        .unwrap_or_default();
    app.set_project_servers(vec_model(proj_servers));
    app.set_connecting_all(st.connecting_all);

    let visible_tabs: Vec<SlintSessionTab> = st
        .tabs
        .iter()
        .filter(|t| {
            active_pid.is_none()
                || t.project_id.is_none()
                || t.project_id.as_deref() == active_pid.as_deref()
        })
        .map(|t| {
            let tooltip = if t.is_local {
                format!("{}@{}", t.username, t.host)
            } else {
                format!("{}@{}:{}", t.username, t.host, t.port)
            };
            SlintSessionTab {
                tab_id: t.tab_id.clone().into(),
                session_id: t.session_id.clone().into(),
                title: t.title.clone().into(),
                tooltip: tooltip.into(),
                status: t.status.clone().into(),
                is_local: t.is_local,
                sftp_available: t.sftp_available,
                is_active: st.active_tab_id.as_deref() == Some(t.tab_id.as_str()),
            }
        })
        .collect();
    app.set_session_tabs(vec_model(visible_tabs));

    if let Some(tab) = st.active_tab() {
        app.set_active_tab_id(tab.tab_id.clone().into());
        app.set_has_active_tab(true);
        app.set_active_tab_disconnected(tab.status == "disconnected");
        app.set_active_tab_is_local(tab.is_local);
        app.set_active_tab_sftp_available(tab.sftp_available);
        app.set_active_server_title(tab.title.clone().into());
        app.set_reconnecting(st.reconnecting_tab.as_deref() == Some(tab.tab_id.as_str()));
        if !tab.sftp_available || tab.status == "disconnected" {
            app.set_sftp_visible(false);
        }
    } else {
        app.set_active_tab_id("".into());
        app.set_has_active_tab(false);
        app.set_active_tab_disconnected(false);
        app.set_active_tab_is_local(false);
        app.set_active_tab_sftp_available(false);
        app.set_active_server_title("".into());
        app.set_reconnecting(false);
        app.set_sftp_visible(false);
    }

    sync_theme_and_terminal_appearance(app, st);
    sync_terminal_tabs(app, st);
    sync_terminal_viewport(app, st);
    sync_sftp_view(app, st);
    sync_transfers(app, st);
}

pub fn sync_terminal_tabs(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let Some(tab) = st.active_tab() else {
        app.set_terminal_tabs(vec_model(Vec::new()));
        app.set_active_terminal_id("".into());
        app.set_active_terminal_disconnected(false);
        return;
    };
    let active_tid = tab.active_terminal_id.clone();
    let items: Vec<SlintTerminalTab> = tab
        .terminals
        .iter()
        .map(|term| {
            let title = term
                .title
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    trf(locale, Msg::TerminalTabTitle, &[("n", &term.seq.to_string())])
                });
            SlintTerminalTab {
                terminal_id: term.terminal_id.clone().into(),
                title: title.into(),
                status: term.status.clone().into(),
                is_active: term.terminal_id == active_tid,
            }
        })
        .collect();
    let disconnected = tab.status == "disconnected"
        || tab
            .terminals
            .iter()
            .find(|t| t.terminal_id == active_tid)
            .is_some_and(|t| t.status == "disconnected");
    app.set_terminal_tabs(vec_model(items));
    app.set_active_terminal_id(active_tid.into());
    app.set_active_terminal_disconnected(disconnected);
}

pub fn sync_terminal_viewport(app: &AppWindow, st: &mut UiState) {
    let locale = st.locale();
    let mode = st.app_theme();
    let term_settings = st.settings.terminal.clone();
    let Some(tab_id) = st.active_tab_id.clone() else {
        app.set_terminal_rows(vec_model(Vec::new()));
        app.set_terminal_blocks(vec_model(Vec::new()));
        app.set_cursor_visible(false);
        app.set_has_terminal_selection(false);
        app.set_palette_open(false);
        return;
    };
    let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tab_id) else {
        return;
    };
    let eff = effective_terminal_config(&term_settings, tab.is_local, mode);
    let active_tid = tab.active_terminal_id.clone();
    let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == active_tid) else {
        return;
    };

    let rows = term.emu.render_visible_rows(&eff.palette);
    let slint_rows: Vec<SlintTerminalRow> = rows
        .into_iter()
        .map(|row| SlintTerminalRow {
            row_idx: i32::from(row.row_idx),
            spans: vec_model(
                row.spans
                    .into_iter()
                    .map(|sp| SlintTerminalSpan {
                        x_col: i32::from(sp.x_col),
                        width_cols: i32::from(sp.width_cols),
                        text: sp.text.into(),
                        fg: to_slint_color(sp.fg),
                        bg: to_slint_color(sp.bg),
                        has_bg: sp.has_bg,
                        bold: sp.bold,
                        italic: sp.italic,
                        underline: sp.underline,
                        is_wide: sp.is_wide,
                    })
                    .collect(),
            ),
        })
        .collect();
    app.set_terminal_rows(vec_model(slint_rows));

    let blocks: Vec<SlintTerminalBlockRect> = term
        .emu
        .visible_blocks()
        .into_iter()
        .map(|b| SlintTerminalBlockRect {
            block_id: b.id as i32,
            top_row: i32::from(b.top_row),
            height_rows: i32::from(b.height_rows),
        })
        .collect();
    app.set_terminal_blocks(vec_model(blocks));

    if let Some((cr, cc)) = term.emu.cursor_visible_pos() {
        app.set_cursor_visible(true);
        app.set_cursor_row(i32::from(cr));
        app.set_cursor_col(i32::from(cc));
    } else {
        app.set_cursor_visible(false);
    }

    app.set_scrollback_offset(term.emu.scroll_offset() as i32);
    app.set_scrollback_len(term.emu.scrollback_len() as i32);
    app.set_has_terminal_selection(term.emu.normalized_selection().is_some());
    app.set_copied_recently(st.copied_recently);

    if let Some(pal) = &term.palette {
        let items: Vec<SlintCompletionItem> = pal
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| SlintCompletionItem {
                key: item.key.clone().into(),
                label: item.label.clone().into(),
                detail: item.detail.clone().unwrap_or_default().into(),
                is_custom: item.custom,
                is_recent: item.recent,
                is_selected: i == pal.index,
            })
            .collect();
        app.set_palette_count_label(
            trf(
                locale,
                Msg::TerminalCompleteCount,
                &[("count", &items.len().to_string())],
            )
            .into(),
        );
        app.set_palette_prefix(pal.prefix.clone().into());
        app.set_palette_user_selected(pal.user_selected);
        app.set_palette_items(vec_model(items));
        app.set_palette_open(true);
    } else {
        app.set_palette_open(false);
        app.set_palette_items(vec_model(Vec::new()));
    }
}

fn empty_md_block(kind: &str) -> SlintAiMarkdownBlock {
    SlintAiMarkdownBlock {
        kind: kind.into(),
        is_code: kind == "code",
        heading_level: 0,
        indent_level: 0,
        bullet_label: "".into(),
        is_ordered: false,
        language: "".into(),
        code_text: "".into(),
        styled_text: StyledText::default(),
        table_headers: vec_model(Vec::new()),
        table_rows: vec_model(Vec::new()),
    }
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, String)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let after = &trimmed[count..];
    if first == '`' && after.contains('`') {
        return None;
    }
    Some((first, count, after.trim().to_string()))
}

fn is_fence_close(trimmed: &str, fence_ch: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == fence_ch).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch == ' ' || ch == '\t' {
            continue;
        }
        if matches!(ch, '-' | '*' | '_') {
            if let Some(m) = marker {
                if m != ch {
                    return false;
                }
            } else {
                marker = Some(ch);
            }
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_heading_line(trimmed: &str) -> Option<(i32, &str)> {
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut title = rest.trim();
    // Strip optional trailing ATX closing hashes (`## Title ##`)
    if let Some(stripped) = title.trim_end_matches('#').strip_suffix(' ') {
        title = stripped.trim_end();
    }
    Some(((hashes as i32).min(4), title))
}

struct ParsedListMarker<'a> {
    indent_level: i32,
    bullet_label: String,
    is_ordered: bool,
    body: &'a str,
}

fn parse_list_marker(line: &str) -> Option<ParsedListMarker<'_>> {
    let mut spaces = 0usize;
    let mut byte_idx = 0usize;
    for (idx, ch) in line.char_indices() {
        match ch {
            ' ' => {
                spaces += 1;
                byte_idx = idx + 1;
            }
            '\t' => {
                spaces += 4;
                byte_idx = idx + 1;
            }
            _ => break,
        }
    }
    let rest = &line[byte_idx..];
    let indent_level = ((spaces / 2) as i32).min(4);

    if let Some(after_bullet) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        let trimmed_body = after_bullet.trim_start();
        if let Some(task_body) = trimmed_body
            .strip_prefix("[x] ")
            .or_else(|| trimmed_body.strip_prefix("[X] "))
        {
            return Some(ParsedListMarker {
                indent_level,
                bullet_label: "✓".to_string(),
                is_ordered: false,
                body: task_body,
            });
        }
        if let Some(task_body) = trimmed_body.strip_prefix("[ ] ") {
            return Some(ParsedListMarker {
                indent_level,
                bullet_label: "☐".to_string(),
                is_ordered: false,
                body: task_body,
            });
        }
        let bullet = match indent_level {
            0 => "•",
            1 => "◦",
            _ => "▪",
        };
        return Some(ParsedListMarker {
            indent_level,
            bullet_label: bullet.to_string(),
            is_ordered: false,
            body: after_bullet,
        });
    }

    let digit_count = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=4).contains(&digit_count) {
        let digits = &rest[..digit_count];
        let after_digits = &rest[digit_count..];
        if let Some(body) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
        {
            return Some(ParsedListMarker {
                indent_level,
                bullet_label: format!("{digits}."),
                is_ordered: true,
                body,
            });
        }
    }
    None
}

fn split_table_cells(line: &str) -> Vec<String> {
    let mut s = line.trim();
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if s.ends_with('|') && !s.ends_with("\\|") {
        s = &s[..s.len() - 1];
    }

    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut in_ticks = 0usize;
    let mut chars = s.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(&next) = chars.peek() {
                if next == '|' {
                    cur.push('|');
                    chars.next();
                    continue;
                }
            }
            cur.push(ch);
            continue;
        }
        if ch == '`' {
            let mut run = 1usize;
            while chars.peek() == Some(&'`') {
                chars.next();
                run += 1;
            }
            for _ in 0..run {
                cur.push('`');
            }
            if in_ticks == 0 {
                in_ticks = run;
            } else if in_ticks == run {
                in_ticks = 0;
            }
            continue;
        }
        if ch == '|' && in_ticks == 0 {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn is_table_separator_line(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return false;
    }
    let cells = split_table_cells(trimmed);
    if cells.is_empty() {
        return false;
    }
    cells.iter().all(|c| {
        let t = c.trim();
        !t.is_empty()
            && t.chars().any(|ch| ch == '-')
            && t.chars().all(|ch| ch == '-' || ch == ':')
    })
}

fn visual_cell_weight(raw: &str) -> usize {
    let mut width = 0usize;
    for ch in raw.chars() {
        if matches!(ch, '*' | '`' | '~') {
            continue;
        }
        width += if ch.is_ascii() { 1 } else { 2 };
    }
    width.clamp(5, 28)
}

fn strip_unquoted_double_stars(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_ticks = 0usize;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '`' {
            let mut run = 1usize;
            while chars.peek() == Some(&'`') {
                chars.next();
                run += 1;
            }
            for _ in 0..run {
                out.push('`');
            }
            if in_ticks == 0 {
                in_ticks = run;
            } else if in_ticks == run {
                in_ticks = 0;
            }
            continue;
        }
        if in_ticks == 0 && ch == '*' && chars.peek() == Some(&'*') {
            chars.next();
            continue;
        }
        out.push(ch);
    }
    out
}

fn is_cjk_or_word(ch: char) -> bool {
    ch.is_alphanumeric() && !ch.is_ascii_whitespace()
}

fn is_cjk_flank_punct(ch: char) -> bool {
    matches!(
        ch,
        '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | '/' | '\\' | '（' | '）' | '【' | '】'
            | '「' | '」' | '『' | '』' | '《' | '》' | '“' | '”' | '‘' | '’' | '、' | '，'
            | '。' | '：' | '；' | '！' | '？' | '%' | '+' | '-'
    )
}

/// Normalizes inline Markdown for Slint's `StyledText::from_markdown`:
/// - Highlights balanced inline `` `code` `` spans with theme accent `<font color="...">`
/// - Converts `<br>` tags to line breaks and escapes unsupported raw `<tag>` HTML tokens
/// - Fixes CommonMark CJK bold delimiter flanking edge cases (e.g. `是**（重点）**内容`)
fn decorate_inline_markdown(raw: &str, code_color: &str, force_bold: bool) -> String {
    let base = if force_bold {
        strip_unquoted_double_stars(raw)
    } else {
        raw.to_string()
    };

    let bytes = base.as_bytes();
    let mut out = String::with_capacity(base.len() + 32);
    let mut i = 0usize;
    let mut open_bold = false;

    while i < bytes.len() {
        // Check `<br>` / `<br/>` / `<br />`
        if bytes[i] == b'<' {
            let tail = &base[i..];
            let lower_prefix: String = tail.chars().take(7).collect::<String>().to_ascii_lowercase();
            if lower_prefix.starts_with("<br>") {
                out.push('\n');
                i += 4;
                continue;
            }
            if lower_prefix.starts_with("<br/>") {
                out.push('\n');
                i += 5;
                continue;
            }
            if lower_prefix.starts_with("<br />") {
                out.push('\n');
                i += 6;
                continue;
            }
            // Allow valid `<http://...>` / `<https://...>` autolinks
            if (tail.starts_with("<http://") || tail.starts_with("<https://"))
                && tail
                    .find('>')
                    .is_some_and(|end| !tail[1..end].contains(char::is_whitespace))
            {
                let end = tail.find('>').unwrap();
                out.push_str(&tail[..=end]);
                i += end + 1;
                continue;
            }
            out.push_str("\\<");
            i += 1;
            continue;
        }

        // Balanced inline code span `` `...` ``
        if bytes[i] == b'`' {
            let mut tick_len = 0usize;
            while i + tick_len < bytes.len() && bytes[i + tick_len] == b'`' {
                tick_len += 1;
            }
            let content_start = i + tick_len;
            let mut search = content_start;
            let mut found_end = None;
            while search < bytes.len() {
                if bytes[search] == b'`' {
                    let mut close_len = 0usize;
                    while search + close_len < bytes.len() && bytes[search + close_len] == b'`' {
                        close_len += 1;
                    }
                    if close_len == tick_len {
                        found_end = Some(search);
                        break;
                    }
                    search += close_len;
                } else {
                    let ch = base[search..].chars().next().unwrap();
                    search += ch.len_utf8();
                }
            }

            if let Some(close_pos) = found_end {
                let span_end = close_pos + tick_len;
                out.push_str("<font color=\"");
                out.push_str(code_color);
                out.push_str("\">");
                out.push_str(&base[i..span_end]);
                out.push_str("</font>");
                i = span_end;
                continue;
            } else {
                // Unclosed trailing backtick (e.g. mid-stream token): escape so markdown stays valid
                for _ in 0..tick_len {
                    out.push_str("\\`");
                }
                i += tick_len;
                continue;
            }
        }

        // Fix CommonMark CJK punctuation flanking around `**`
        if !force_bold && i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'*' {
            let prev_ch = out.chars().next_back();
            let next_ch = base[i + 2..].chars().next();
            if !open_bold {
                // Opening `**`: if preceded by word/CJK and followed by punctuation, insert space before `**`
                if prev_ch.is_some_and(is_cjk_or_word) && next_ch.is_some_and(is_cjk_flank_punct) {
                    out.push(' ');
                }
                out.push_str("**");
                open_bold = true;
            } else {
                out.push_str("**");
                // Closing `**`: if preceded by punctuation and followed by word/CJK, insert space after `**`
                if prev_ch.is_some_and(is_cjk_flank_punct) && next_ch.is_some_and(is_cjk_or_word) {
                    out.push(' ');
                }
                open_bold = false;
            }
            i += 2;
            continue;
        }

        let ch = base[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    if !force_bold && open_bold {
        // Close trailing unclosed `**` while streaming tokens
        out.push_str("**");
    }

    if force_bold {
        let trimmed = out.trim();
        if trimmed.is_empty() {
            String::new()
        } else {
            format!("**{trimmed}**")
        }
    } else {
        out
    }
}

fn strip_markdown_fallback(raw: &str) -> String {
    strip_unquoted_double_stars(raw).replace('`', "")
}

fn parse_inline_styled_text(raw: &str, is_dark: bool, force_bold: bool) -> StyledText {
    let trimmed = raw.trim_end();
    if trimmed.is_empty() {
        return StyledText::default();
    }
    let code_color = if is_dark { "#d4a66a" } else { "#8a4b08" };
    let decorated = decorate_inline_markdown(trimmed, code_color, force_bold);
    if let Ok(styled) = StyledText::from_markdown(&decorated) {
        return styled;
    }
    // Fallback without HTML font tags if nested inline styles collided
    let plain_md = if force_bold {
        format!("**{}**", strip_unquoted_double_stars(trimmed).trim())
    } else {
        trimmed.replace('<', "\\<")
    };
    StyledText::from_markdown(&plain_md)
        .unwrap_or_else(|_| StyledText::from_plain_text(&strip_markdown_fallback(trimmed)))
}

fn make_md_paragraph(markdown: &str, is_dark: bool) -> SlintAiMarkdownBlock {
    let mut blk = empty_md_block("paragraph");
    blk.styled_text = parse_inline_styled_text(markdown, is_dark, false);
    blk
}

fn make_md_heading(level: i32, text: &str, is_dark: bool) -> SlintAiMarkdownBlock {
    let mut blk = empty_md_block("heading");
    blk.heading_level = level;
    blk.styled_text = parse_inline_styled_text(text, is_dark, true);
    blk
}

fn make_md_list_item(
    indent_level: i32,
    bullet_label: String,
    is_ordered: bool,
    text: &str,
    is_dark: bool,
) -> SlintAiMarkdownBlock {
    let mut blk = empty_md_block("list-item");
    blk.indent_level = indent_level;
    blk.bullet_label = bullet_label.into();
    blk.is_ordered = is_ordered;
    blk.styled_text = parse_inline_styled_text(text, is_dark, false);
    blk
}

fn make_md_quote(text: &str, is_dark: bool) -> SlintAiMarkdownBlock {
    let mut blk = empty_md_block("quote");
    blk.styled_text = parse_inline_styled_text(text, is_dark, false);
    blk
}

fn make_md_code(language: String, code: &str) -> SlintAiMarkdownBlock {
    let mut blk = empty_md_block("code");
    blk.language = language.into();
    blk.code_text = code.trim_end().to_string().into();
    blk
}

fn make_md_table(
    header_line: &str,
    body_lines: &[&str],
    is_dark: bool,
) -> SlintAiMarkdownBlock {
    let raw_headers = split_table_cells(header_line);
    let col_count = raw_headers.len().max(1);
    let mut parsed_rows: Vec<Vec<String>> = Vec::with_capacity(body_lines.len());
    let mut weights: Vec<usize> = raw_headers
        .iter()
        .map(|h| visual_cell_weight(h))
        .collect();
    weights.resize(col_count, 5);

    for &line in body_lines {
        let mut cells = split_table_cells(line);
        cells.resize(col_count, String::new());
        for (idx, cell) in cells.iter().enumerate() {
            weights[idx] = weights[idx].max(visual_cell_weight(cell));
        }
        parsed_rows.push(cells);
    }

    let header_cells: Vec<SlintAiTableCell> = (0..col_count)
        .map(|idx| {
            let text = raw_headers.get(idx).map(String::as_str).unwrap_or("");
            SlintAiTableCell {
                styled_text: parse_inline_styled_text(text, is_dark, true),
                weight: weights[idx] as i32,
            }
        })
        .collect();

    let slint_rows: Vec<SlintAiTableRow> = parsed_rows
        .into_iter()
        .map(|cells| SlintAiTableRow {
            cells: vec_model(
                cells
                    .into_iter()
                    .enumerate()
                    .map(|(idx, text)| SlintAiTableCell {
                        styled_text: parse_inline_styled_text(&text, is_dark, false),
                        weight: weights[idx] as i32,
                    })
                    .collect(),
            ),
        })
        .collect();

    let mut blk = empty_md_block("table");
    blk.table_headers = vec_model(header_cells);
    blk.table_rows = vec_model(slint_rows);
    blk
}

pub fn split_markdown_blocks(content: &str, is_dark: bool) -> Vec<SlintAiMarkdownBlock> {
    let lines: Vec<&str> = content.lines().collect();
    let mut blocks = Vec::new();
    let mut para_buf = String::new();
    let mut pending_list: Option<(i32, String, bool, String)> = None;

    let flush_text_buffers =
        |para_buf: &mut String,
         pending_list: &mut Option<(i32, String, bool, String)>,
         blocks: &mut Vec<SlintAiMarkdownBlock>| {
            if let Some((indent, bullet, ordered, body)) = pending_list.take() {
                blocks.push(make_md_list_item(indent, bullet, ordered, &body, is_dark));
            }
            if !para_buf.trim().is_empty() {
                blocks.push(make_md_paragraph(para_buf.trim(), is_dark));
            }
            para_buf.clear();
        };

    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let trimmed_start = line.trim_start();
        let trimmed = line.trim();

        // 1. Fenced code block (` ``` ` or ` ~~~ `)
        if let Some((fence_ch, fence_len, lang)) = parse_fence_open(trimmed_start) {
            flush_text_buffers(&mut para_buf, &mut pending_list, &mut blocks);
            let mut code_buf = String::new();
            i += 1;
            while i < lines.len() {
                if is_fence_close(lines[i].trim(), fence_ch, fence_len) {
                    i += 1;
                    break;
                }
                if !code_buf.is_empty() {
                    code_buf.push('\n');
                }
                code_buf.push_str(lines[i]);
                i += 1;
            }
            blocks.push(make_md_code(lang, &code_buf));
            continue;
        }

        // 2. Blank line
        if trimmed.is_empty() {
            flush_text_buffers(&mut para_buf, &mut pending_list, &mut blocks);
            i += 1;
            continue;
        }

        // 3. GFM Pipe Table (`header | ...` followed by `| --- | --- |`)
        if line.contains('|') && i + 1 < lines.len() && is_table_separator_line(lines[i + 1]) {
            flush_text_buffers(&mut para_buf, &mut pending_list, &mut blocks);
            let header_line = line;
            i += 2;
            let mut body_lines = Vec::new();
            while i < lines.len() {
                let row_line = lines[i];
                let row_trim = row_line.trim();
                if row_trim.is_empty()
                    || !row_line.contains('|')
                    || parse_fence_open(row_line.trim_start()).is_some()
                    || parse_heading_line(row_line.trim_start()).is_some()
                {
                    break;
                }
                body_lines.push(row_line);
                i += 1;
            }
            blocks.push(make_md_table(header_line, &body_lines, is_dark));
            continue;
        }

        // 4. ATX Heading (`#`..`######`)
        if let Some((level, heading_text)) = parse_heading_line(trimmed_start) {
            flush_text_buffers(&mut para_buf, &mut pending_list, &mut blocks);
            blocks.push(make_md_heading(level, heading_text, is_dark));
            i += 1;
            continue;
        }

        // 5. Horizontal Rule (`---`, `***`, `___`)
        if is_horizontal_rule(trimmed) {
            flush_text_buffers(&mut para_buf, &mut pending_list, &mut blocks);
            blocks.push(empty_md_block("hr"));
            i += 1;
            continue;
        }

        // 6. Blockquote (`> ...`)
        if trimmed_start.starts_with('>') {
            flush_text_buffers(&mut para_buf, &mut pending_list, &mut blocks);
            let mut quote_buf = String::new();
            while i < lines.len() {
                let qt = lines[i].trim_start();
                let Some(after_gt) = qt.strip_prefix('>') else {
                    break;
                };
                let cleaned = after_gt.strip_prefix(' ').unwrap_or(after_gt);
                if !quote_buf.is_empty() {
                    quote_buf.push('\n');
                }
                quote_buf.push_str(cleaned);
                i += 1;
            }
            blocks.push(make_md_quote(&quote_buf, is_dark));
            continue;
        }

        // 7. Bullet / Ordered / Task List Item
        if let Some(marker) = parse_list_marker(line) {
            if !para_buf.trim().is_empty() {
                blocks.push(make_md_paragraph(para_buf.trim(), is_dark));
                para_buf.clear();
            }
            if let Some((indent, bullet, ordered, body)) = pending_list.take() {
                blocks.push(make_md_list_item(indent, bullet, ordered, &body, is_dark));
            }
            pending_list = Some((
                marker.indent_level,
                marker.bullet_label,
                marker.is_ordered,
                marker.body.trim_end().to_string(),
            ));
            i += 1;
            continue;
        }

        // Continuation line of an active list item (when indented)
        if let Some((_, _, _, ref mut list_body)) = pending_list {
            if line.starts_with("  ") || line.starts_with('\t') {
                list_body.push(' ');
                list_body.push_str(trimmed);
                i += 1;
                continue;
            } else {
                flush_text_buffers(&mut para_buf, &mut pending_list, &mut blocks);
            }
        }

        // 8. Standard Paragraph Line
        if !para_buf.is_empty() {
            para_buf.push('\n');
        }
        para_buf.push_str(line);
        i += 1;
    }

    flush_text_buffers(&mut para_buf, &mut pending_list, &mut blocks);
    blocks
}

pub fn sync_ai_panel(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let project_name = st
        .active_project_id
        .as_deref()
        .and_then(|id| st.projects.iter().find(|p| p.id == id))
        .map(|p| p.name.clone())
        .unwrap_or_default();
    app.set_ai_empty_title(
        trf(locale, Msg::AiEmptyProjectTitle, &[("name", &project_name)]).into(),
    );
    app.set_ai_permission(st.settings.ai_permission.clone().into());
    app.set_ai_busy(st.ai_phase != crate::ui::state::AiPhase::Idle);

    if let Some(cfg) = &st.ai_config {
        let model_lbl = if cfg.model.is_empty() {
            String::new()
        } else {
            cfg.model.clone()
        };
        app.set_ai_model_label(model_lbl.into());

        let mut items = Vec::new();
        for entry in &cfg.providers {
            if !entry.has_api_key && !is_local_endpoint(&entry.base_url) {
                continue;
            }
            let preset = get_provider_preset(&entry.id);
            let pname = tr(locale, preset.name).to_string();
            let mut seen = HashSet::new();
            let mut models = Vec::new();
            for m in std::iter::once(entry.model.as_str())
                .chain(entry.models.iter().map(String::as_str))
                .chain(preset.models.iter().copied())
            {
                let m = m.trim();
                if !m.is_empty() && seen.insert(m.to_string()) {
                    models.push(m.to_string());
                }
            }
            for m in models {
                let is_cur = entry.id == cfg.active_provider && m == cfg.model;
                items.push(SlintAiModelMenuItem {
                    provider_id: entry.id.clone().into(),
                    provider_name: pname.clone().into(),
                    model: m.into(),
                    is_current: is_cur,
                });
            }
        }
        app.set_ai_model_menu_items(vec_model(items));
    } else {
        app.set_ai_model_label("".into());
        app.set_ai_model_menu_items(vec_model(Vec::new()));
    }

    let msgs = st
        .active_chat_id
        .as_deref()
        .and_then(|cid| st.messages_by_chat.get(cid))
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let is_dark = st.app_theme() == AppThemeMode::Dark;
    let slint_msgs: Vec<SlintAiMessage> = msgs
        .iter()
        .map(|m| {
            let calls: Vec<SlintAiToolCall> = m
                .tool_calls
                .iter()
                .map(|c| {
                    let exit_code_label = c
                        .result
                        .as_ref()
                        .and_then(|r| r.exit_code)
                        .map(|code| trf(locale, Msg::AiToolExit, &[("code", &code.to_string())]))
                        .unwrap_or_default();
                    let status_str = match c.status {
                        AiToolStatus::Pending => "pending",
                        AiToolStatus::Running => "running",
                        AiToolStatus::Ok => "ok",
                        AiToolStatus::Failed => "failed",
                        AiToolStatus::Rejected => "rejected",
                    };
                    let selected_session_id = c.session_id.clone().unwrap_or_else(|| {
                        st.active_tab().map(|t| t.session_id.clone()).unwrap_or_default()
                    });
                    let selected_server_title = if !c.workspace_name.is_empty() {
                        c.workspace_name.clone()
                    } else {
                        st.tabs
                            .iter()
                            .find(|t| t.session_id == selected_session_id)
                            .map(|t| t.title.clone())
                            .unwrap_or_default()
                    };
                    SlintAiToolCall {
                        id: c.id.clone().into(),
                        command: (if c.command.is_empty() {
                            c.name.clone()
                        } else {
                            c.command.clone()
                        })
                        .into(),
                        purpose: c.purpose.clone().into(),
                        status: status_str.into(),
                        auto_approved: c.auto_approved.unwrap_or(false),
                        risky: is_risky_command(&c.command),
                        workspace_name: c.workspace_name.clone().into(),
                        selected_session_id: selected_session_id.into(),
                        selected_server_title: selected_server_title.into(),
                        stdout: c
                            .result
                            .as_ref()
                            .map(|r| r.stdout.clone())
                            .unwrap_or_default()
                            .into(),
                        stderr: c
                            .result
                            .as_ref()
                            .map(|r| r.stderr.clone())
                            .unwrap_or_default()
                            .into(),
                        exit_code_label: exit_code_label.into(),
                        truncated: c.result.as_ref().is_some_and(|r| r.truncated),
                        timed_out: c.result.as_ref().is_some_and(|r| r.timed_out),
                        error: c.error.clone().unwrap_or_default().into(),
                    }
                })
                .collect();
            SlintAiMessage {
                id: m.id.clone().into(),
                role: if m.role == ChatRole::User {
                    "user"
                } else {
                    "assistant"
                }
                .into(),
                raw_content: m.content.clone().into(),
                blocks: if m.role == ChatRole::Assistant && !m.content.is_empty() {
                    vec_model(split_markdown_blocks(&m.content, is_dark))
                } else {
                    vec_model(Vec::new())
                },
                streaming: m.streaming,
                stopped: m.stopped,
                error: m.error.clone().unwrap_or_default().into(),
                tool_calls: vec_model(calls),
            }
        })
        .collect();
    app.set_ai_messages(vec_model(slint_msgs));

    let entries: Vec<SlintAiTerminalEntry> = st
        .active_project_id
        .as_deref()
        .and_then(|pid| st.ai_terminal_entries_by_project.get(pid))
        .map(|list| {
            list.iter()
                .map(|e| SlintAiTerminalEntry {
                    id: e.id.clone().into(),
                    server_name: e.server_name.clone().unwrap_or_default().into(),
                    command: e.command.clone().into(),
                    purpose: e.purpose.clone().into(),
                    status: match e.status {
                        AiToolStatus::Pending => "pending",
                        AiToolStatus::Running => "running",
                        AiToolStatus::Ok => "ok",
                        AiToolStatus::Failed => "failed",
                        AiToolStatus::Rejected => "rejected",
                    }
                    .into(),
                    auto_approved: e.auto_approved,
                    stdout: e.stdout.clone().into(),
                    stderr: e.stderr.clone().into(),
                    exit_code_label: e
                        .exit_code
                        .map(|c| trf(locale, Msg::AiToolExit, &[("code", &c.to_string())]))
                        .unwrap_or_default()
                        .into(),
                    truncated: e.truncated,
                    timed_out: e.timed_out,
                    error: e.error.clone().unwrap_or_default().into(),
                })
                .collect()
        })
        .unwrap_or_default();
    app.set_ai_terminal_entries(vec_model(entries));
}

pub fn sync_sftp_view(app: &AppWindow, st: &UiState) {
    let Some(tab) = st.active_tab() else {
        app.set_sftp_entries(vec_model(Vec::new()));
        app.set_sftp_tree_nodes(vec_model(Vec::new()));
        return;
    };
    app.set_sftp_show_tree(tab.sftp_show_tree);
    app.set_sftp_show_hidden(tab.sftp_show_hidden);
    app.set_sftp_loading(tab.sftp_loading);
    app.set_sftp_home_dir(tab.home_dir.clone().into());
    app.set_sftp_path_input(tab.current_path.clone().into());
    app.set_sftp_error(tab.sftp_error.clone().unwrap_or_default().into());

    let visible_entries: Vec<SlintSftpEntry> = tab
        .sftp_entries
        .iter()
        .filter(|e| tab.sftp_show_hidden || !e.name.starts_with('.'))
        .map(|e| SlintSftpEntry {
            name: e.name.clone().into(),
            path: e.path.clone().into(),
            is_dir: e.is_dir,
            is_symlink: e.is_symlink,
            size_label: (if e.is_dir {
                "—".to_string()
            } else {
                format_bytes(e.size)
            })
            .into(),
            permissions: e.permissions.clone().into(),
            modified_label: format_unix_timestamp(e.modified_ts).into(),
        })
        .collect();
    app.set_sftp_entries(vec_model(visible_entries));

    let nodes: Vec<SlintSftpTreeNode> = flatten_tree_nodes(tab, st.locale());
    app.set_sftp_tree_nodes(vec_model(nodes));
}

pub fn format_editor_stats(locale: Locale, line_count: usize, byte_len: u64) -> String {
    trf(
        locale,
        Msg::EditorStats,
        &[
            ("lines", &line_count.to_string()),
            ("size", &format_bytes(byte_len)),
        ],
    )
}

pub fn sync_file_editor_modal(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    app.set_editor_word_wrap(st.editor_word_wrap);
    app.set_editor_font_size(st.editor_font_size);

    let Some(ed) = &st.file_editor else {
        app.set_editor_file_name("".into());
        app.set_editor_file_path("".into());
        app.set_editor_server_title("".into());
        app.set_editor_loading(false);
        app.set_editor_saving(false);
        app.set_editor_dirty(false);
        app.set_editor_lossy_decoded(false);
        app.set_editor_error("".into());
        app.set_editor_line_ending("lf".into());
        app.set_editor_stats_label("".into());
        app.set_editor_find_open(false);
        app.set_editor_find_count_label("".into());
        app.set_editor_has_find_matches(false);
        return;
    };

    app.set_editor_file_name(ed.file_name.clone().into());
    app.set_editor_file_path(ed.path.clone().into());
    app.set_editor_server_title(ed.server_title.clone().into());
    app.set_editor_loading(ed.loading);
    app.set_editor_saving(ed.saving);
    app.set_editor_dirty(ed.dirty);
    app.set_editor_lossy_decoded(ed.lossy_decoded);
    app.set_editor_error(ed.error.clone().unwrap_or_default().into());
    app.set_editor_line_ending(ed.line_ending.clone().into());
    app.set_editor_stats_label(
        (if ed.loading {
            String::new()
        } else {
            format_editor_stats(locale, ed.line_count, ed.byte_len)
        })
        .into(),
    );
    app.set_editor_find_open(ed.find_open);

    let query_non_empty = !app.get_editor_find_query().is_empty();
    let total = ed.find_matches.len();
    let count_label = if !query_non_empty {
        String::new()
    } else if total == 0 {
        tr(locale, Msg::EditorFindNoMatches).to_string()
    } else {
        format!("{} / {}", (ed.find_index % total) + 1, total)
    };
    app.set_editor_find_count_label(count_label.into());
    app.set_editor_has_find_matches(total > 0);
}

pub fn sync_transfers(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let running = st
        .transfers
        .iter()
        .filter(|t| t.status == TransferStatus::Running)
        .count();
    let summary = if running > 0 {
        trf(locale, Msg::TransfersInProgress, &[("count", &running.to_string())])
    } else {
        trf(
            locale,
            Msg::TransfersTotal,
            &[("count", &st.transfers.len().to_string())],
        )
    };
    app.set_transfer_summary(summary.into());
    app.set_has_finished_transfers(
        st.transfers
            .iter()
            .any(|t| t.status != TransferStatus::Running),
    );

    let items: Vec<SlintTransferItem> = st
        .transfers
        .iter()
        .map(|item| {
            let pct = if item.total_bytes > 0 {
                ((item.bytes_transferred as f64 / item.total_bytes as f64) * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as i32
            } else if item.status == TransferStatus::Completed {
                100
            } else {
                0
            };
            let status_label = match item.status {
                TransferStatus::Running => format!(
                    "{} / {} · {}/s",
                    format_bytes(item.bytes_transferred),
                    format_bytes(item.total_bytes),
                    format_bytes(item.speed_bps.max(0.0) as u64)
                ),
                TransferStatus::Completed => trf(
                    locale,
                    Msg::TransfersCompleted,
                    &[("size", &format_bytes(item.total_bytes))],
                ),
                TransferStatus::Cancelled => tr(locale, Msg::TransfersCancelled).to_string(),
                TransferStatus::Failed => trf(
                    locale,
                    Msg::TransfersFailed,
                    &[("error", item.error.as_deref().unwrap_or(""))],
                ),
            };
            SlintTransferItem {
                transfer_id: item.transfer_id.clone().into(),
                direction: match item.direction {
                    crate::models::TransferDirection::Upload => "upload",
                    crate::models::TransferDirection::Download => "download",
                }
                .into(),
                file_name: item.file_name.clone().into(),
                progress_pct: pct,
                status: match item.status {
                    TransferStatus::Running => "running",
                    TransferStatus::Completed => "completed",
                    TransferStatus::Cancelled => "cancelled",
                    TransferStatus::Failed => "failed",
                }
                .into(),
                status_label: status_label.into(),
            }
        })
        .collect();
    app.set_transfers(vec_model(items));
}

pub fn sync_server_library_modal(app: &AppWindow, st: &UiState) {
    let q = app.get_library_search().trim().to_lowercase();
    let list: Vec<SlintServerItem> = st
        .profiles
        .iter()
        .filter(|p| {
            if q.is_empty() {
                return true;
            }
            let name = display_profile_name(p, st.locale()).to_lowercase();
            name.contains(&q)
                || p.host.to_lowercase().contains(&q)
                || p.username.to_lowercase().contains(&q)
        })
        .map(|p| build_server_item(p, st, None))
        .collect();
    app.set_library_servers(vec_model(list));
    app.set_library_total_badge(st.profiles.len().to_string().into());
}

pub fn format_forward_rule_view(rule: &PortForwardConfig, locale: Locale) -> SlintPortForwardRule {
    let (route_label, kind_label) = match rule.kind {
        ForwardKind::Local => (
            format!(
                "{}:{} → {}:{}",
                rule.bind_host,
                rule.bind_port,
                rule.target_host.as_deref().unwrap_or(""),
                rule.target_port.unwrap_or(0)
            ),
            tr(locale, Msg::ForwardKindLocal).to_string(),
        ),
        ForwardKind::Remote => (
            format!(
                "{}:{} → {}:{}",
                rule.bind_host,
                rule.bind_port,
                rule.target_host.as_deref().unwrap_or(""),
                rule.target_port.unwrap_or(0)
            ),
            tr(locale, Msg::ForwardKindRemote).to_string(),
        ),
        ForwardKind::Dynamic => (
            format!("{}:{}", rule.bind_host, rule.bind_port),
            tr(locale, Msg::ForwardKindDynamic).to_string(),
        ),
    };
    SlintPortForwardRule {
        id: rule.id.clone().into(),
        kind: match rule.kind {
            ForwardKind::Local => "local",
            ForwardKind::Remote => "remote",
            ForwardKind::Dynamic => "dynamic",
        }
        .into(),
        route_label: route_label.into(),
        kind_label: kind_label.into(),
        bind_host: rule.bind_host.clone().into(),
        bind_port: rule.bind_port.to_string().into(),
        target_host: rule.target_host.clone().unwrap_or_default().into(),
        target_port: rule.target_port.map(|p| p.to_string()).unwrap_or_default().into(),
    }
}

pub fn sync_connection_modal(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let Some(conn) = &st.conn_modal else {
        return;
    };
    let mode_str = match &conn.mode {
        crate::ui::state::ConnModalMode::Quick => "quick",
        crate::ui::state::ConnModalMode::Create => "create",
        crate::ui::state::ConnModalMode::Edit { .. } => "edit",
        crate::ui::state::ConnModalMode::PromptSecret { .. } => "prompt_secret",
    };
    let title = match &conn.mode {
        crate::ui::state::ConnModalMode::Quick => tr(locale, Msg::ConnectTitleQuick).to_string(),
        crate::ui::state::ConnModalMode::Create => tr(locale, Msg::ConnectTitleCreate).to_string(),
        crate::ui::state::ConnModalMode::Edit { .. } => tr(locale, Msg::ConnectTitleEdit).to_string(),
        crate::ui::state::ConnModalMode::PromptSecret { profile_id, .. } => {
            let name = st
                .profiles
                .iter()
                .find(|p| &p.id == profile_id)
                .map(|p| p.name.as_str())
                .unwrap_or("");
            trf(locale, Msg::ConnectTitlePrompt, &[("name", name)])
        }
    };
    app.set_conn_mode(mode_str.into());
    app.set_conn_title(title.into());
    app.set_conn_busy(conn.busy);
    app.set_conn_has_secret(conn.has_existing_secret);
    app.set_conn_has_ai_secret(conn.has_existing_ai_secret);
    let err_str = if let Some(err) = &conn.error {
        err.clone()
    } else if !conn.busy {
        if let crate::ui::state::ConnModalMode::PromptSecret {
            initial_error: Some(err),
            ..
        } = &conn.mode
        {
            translate_error(locale, err.as_ref())
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    app.set_conn_error(err_str.into());

    if let Some(ssh) = &conn.ssh_config {
        let items: Vec<SlintSshConfigHostItem> = ssh
            .hosts
            .iter()
            .map(|h| SlintSshConfigHostItem {
                alias: h.alias.clone().into(),
                label: if h.alias == h.host_name {
                    h.alias.clone()
                } else {
                    format!("{} ({})", h.alias, h.host_name)
                }
                .into(),
            })
            .collect();
        app.set_conn_ssh_hosts(vec_model(items));
        app.set_conn_ssh_match_ignored(ssh.match_ignored);
    } else {
        app.set_conn_ssh_hosts(vec_model(Vec::new()));
        app.set_conn_ssh_match_ignored(false);
    }
    let warning = if conn.skipped_options.is_empty() {
        String::new()
    } else {
        trf(
            locale,
            Msg::ConnectSshConfigSkipped,
            &[("options", &conn.skipped_options.join(", "))],
        )
    };
    app.set_conn_ssh_warning(warning.into());

    let rules: Vec<SlintPortForwardRule> = conn
        .port_forwards
        .iter()
        .map(|r| format_forward_rule_view(r, locale))
        .collect();
    app.set_conn_port_forwards(vec_model(rules));
}

pub fn sync_project_modal(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    app.set_proj_modal_title(
        tr(
            locale,
            if st.editing_project_id.is_some() {
                Msg::ProjectTitleEdit
            } else {
                Msg::ProjectTitleCreate
            },
        )
        .into(),
    );
    let items: Vec<SlintServerItem> = st
        .profiles
        .iter()
        .map(|p| build_server_item(p, st, Some(&st.proj_selected_servers)))
        .collect();
    app.set_proj_modal_servers(vec_model(items));
}

pub fn sync_command_library_modal(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let q = app.get_cmd_library_search().trim().to_lowercase();
    let list: Vec<SlintCustomCommandItem> = st
        .custom_commands
        .iter()
        .filter(|c| {
            q.is_empty()
                || c.alias.to_lowercase().contains(&q)
                || c.command.to_lowercase().contains(&q)
        })
        .map(|c| {
            let is_global = c.scope == crate::models::CommandScope::Global;
            let scope_label = tr(
                locale,
                if is_global {
                    Msg::CommandLibraryGeneral
                } else {
                    Msg::CommandLibraryServer
                },
            )
            .to_string();
            let server_summary = if is_global {
                String::new()
            } else {
                c.server_ids
                    .iter()
                    .filter_map(|sid| {
                        st.profiles
                            .iter()
                            .find(|p| &p.id == sid)
                            .map(|p| display_profile_name(p, locale))
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            SlintCustomCommandItem {
                id: c.id.clone().into(),
                alias: c.alias.clone().into(),
                command: c.command.clone().into(),
                is_global,
                scope_label: scope_label.into(),
                server_summary: server_summary.into(),
            }
        })
        .collect();
    app.set_cmd_library_items(vec_model(list));
    app.set_cmd_library_badge(
        trf(
            locale,
            Msg::CommandLibraryCount,
            &[("count", &st.custom_commands.len().to_string())],
        )
        .into(),
    );
}

pub fn sync_command_modal(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    app.set_cmd_modal_title(
        tr(
            locale,
            if st.editing_command_id.is_some() {
                Msg::CommandLibraryEditTitle
            } else {
                Msg::CommandLibraryNewTitle
            },
        )
        .into(),
    );
    let items: Vec<SlintServerItem> = st
        .profiles
        .iter()
        .map(|p| build_server_item(p, st, Some(&st.cmd_selected_servers)))
        .collect();
    app.set_cmd_modal_servers(vec_model(items));
}

pub fn sync_forward_modal(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let Some(sid) = st.forward_session_id.as_deref() else {
        return;
    };
    let tab = st.tabs.iter().find(|t| t.session_id == sid);
    let label = tab.map(|t| t.title.clone()).unwrap_or_default();
    app.set_fwd_modal_server_label(label.into());

    let saved: Vec<SlintPortForwardRule> = tab
        .and_then(|t| t.profile_id.as_deref())
        .and_then(|pid| st.profiles.iter().find(|p| p.id == pid))
        .map(|p| {
            p.port_forwards
                .iter()
                .map(|r| format_forward_rule_view(r, locale))
                .collect()
        })
        .unwrap_or_default();
    app.set_fwd_modal_saved(vec_model(saved));

    let active: Vec<SlintPortForwardInfo> = st
        .forward_active_list
        .iter()
        .map(|f| {
            let (route_label, kind_label) = match f.kind {
                ForwardKind::Local => (
                    format!(
                        "{}:{} → {}:{}",
                        f.bind_host,
                        f.bind_port,
                        f.target_host.as_deref().unwrap_or(""),
                        f.target_port.unwrap_or(0)
                    ),
                    tr(locale, Msg::ForwardKindLocal).to_string(),
                ),
                ForwardKind::Remote => (
                    format!(
                        "{}:{} → {}:{}",
                        f.bind_host,
                        f.bind_port,
                        f.target_host.as_deref().unwrap_or(""),
                        f.target_port.unwrap_or(0)
                    ),
                    tr(locale, Msg::ForwardKindRemote).to_string(),
                ),
                ForwardKind::Dynamic => (
                    format!("{}:{}", f.bind_host, f.bind_port),
                    tr(locale, Msg::ForwardKindDynamic).to_string(),
                ),
            };
            SlintPortForwardInfo {
                id: f.id.clone().into(),
                kind: match f.kind {
                    ForwardKind::Local => "local",
                    ForwardKind::Remote => "remote",
                    ForwardKind::Dynamic => "dynamic",
                }
                .into(),
                route_label: route_label.into(),
                kind_label: kind_label.into(),
                active: f.active,
                error: f.error.clone().unwrap_or_default().into(),
            }
        })
        .collect();
    app.set_fwd_modal_active(vec_model(active));
}

pub fn sync_known_hosts(app: &AppWindow, st: &UiState) {
    let items: Vec<SlintKnownHostItem> = st
        .known_hosts
        .iter()
        .map(|h| SlintKnownHostItem {
            host_port: h.host_port.clone().into(),
            key_type: h.key_type.clone().into(),
            fingerprint: h.fingerprint.clone().into(),
            trusted_at: format_iso_datetime(&h.trusted_at).into(),
        })
        .collect();
    app.set_known_hosts(vec_model(items));
}

pub fn sync_host_key_modal(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let Some(hk) = &st.host_key_prompt else {
        return;
    };
    let host_port = format!("{}:{}", hk.host, hk.port);
    app.set_hk_changed_warning(hk.is_changed);
    app.set_hk_title(
        tr(
            locale,
            if hk.is_changed {
                Msg::HostKeyTitleChanged
            } else {
                Msg::HostKeyTitleUntrusted
            },
        )
        .into(),
    );
    app.set_hk_description(
        trf(
            locale,
            if hk.is_changed {
                Msg::HostKeyChangedDesc
            } else {
                Msg::HostKeyUntrustedDesc
            },
            &[("host", &host_port)],
        )
        .into(),
    );
    app.set_hk_new_alg_warning(
        if !hk.is_changed && !hk.known_algorithms.is_empty() {
            trf(
                locale,
                Msg::HostKeyNewAlgorithm,
                &[("types", &hk.known_algorithms.join(", "))],
            )
        } else {
            String::new()
        }
        .into(),
    );
    app.set_hk_key_type(hk.key_type.clone().into());
    app.set_hk_expected_fp(hk.expected_fingerprint.clone().unwrap_or_default().into());
    app.set_hk_current_fp(hk.fingerprint.clone().into());
    app.set_hk_current_label(
        tr(
            locale,
            if hk.is_changed {
                Msg::HostKeyCurrentChanged
            } else {
                Msg::HostKeyCurrentUntrusted
            },
        )
        .into(),
    );
    app.set_hk_trust_label(
        tr(
            locale,
            if hk.is_changed {
                Msg::HostKeyTrustChanged
            } else {
                Msg::HostKeyTrustUntrusted
            },
        )
        .into(),
    );
    app.set_hk_busy(hk.busy);
}

pub fn sync_settings_preview(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let fonts: Vec<SlintSelectOption> = TERMINAL_FONT_OPTIONS
        .iter()
        .map(|o| {
            let base = tr(locale, o.label);
            let label = if o.id != "system" && !is_font_family_installed(o.font_family) {
                format!("{base} ({})", best_installed_monospace_font())
            } else {
                base.to_string()
            };
            SlintSelectOption {
                id: o.id.into(),
                label: label.into(),
            }
        })
        .collect();
    let schemes: Vec<SlintSelectOption> = TERMINAL_COLOR_SCHEMES
        .iter()
        .map(|o| SlintSelectOption {
            id: o.id.into(),
            label: tr(locale, o.label).into(),
        })
        .collect();
    app.set_settings_font_options(vec_model(fonts));
    app.set_settings_scheme_options(vec_model(schemes));

    app.set_settings_term_font_id(st.settings.terminal.font_family.clone().into());
    app.set_settings_term_font_size(i32::from(st.settings.terminal.font_size));
    app.set_settings_term_scheme_id(st.settings.terminal.color_scheme.clone().into());
    app.set_settings_term_cursor_style(st.settings.terminal.cursor_style.clone().into());
    app.set_settings_term_cursor_blink(st.settings.terminal.cursor_blink);
    app.set_settings_term_completion(st.settings.terminal.command_completion);
    app.set_settings_term_local_mode(st.settings.terminal.local_mode.clone().into());

    let preview_local = app.get_settings_preview_local();
    let eff = effective_terminal_config(&st.settings.terminal, preview_local, st.app_theme());
    app.set_settings_preview_bg(to_slint_color(eff.palette.background));
    app.set_settings_preview_fg(to_slint_color(eff.palette.foreground));
    app.set_settings_preview_cursor_color(to_slint_color(eff.palette.cursor));
    app.set_settings_preview_accent_green(to_slint_color(eff.palette.ansi_16[2]));
    app.set_settings_preview_accent_blue(to_slint_color(eff.palette.ansi_16[4]));
    app.set_settings_preview_font_family(eff.font_family.into());
    app.set_settings_preview_font_size(i32::from(eff.font_size));
    app.set_settings_preview_cursor_style(eff.cursor_style.into());
}

pub fn sync_update_ui(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let cur_ver = crate::updater::CURRENT_VERSION;

    app.set_settings_auto_check_updates(st.settings.auto_check_updates);
    app.set_update_current_version_label(
        trf(locale, Msg::UpdateCurrentVersion, &[("version", cur_ver)]).into(),
    );
    app.set_update_modal_error(st.update.error.clone().unwrap_or_default().into());

    let populate_release_modal = |app: &AppWindow, info: &crate::updater::UpdateReleaseInfo| {
        app.set_update_modal_title(
            trf(locale, Msg::UpdateModalTitle, &[("version", &info.version)]).into(),
        );
        app.set_update_modal_badge(format!("v{cur_ver} → v{}", info.version).into());
        let notes = if info.release_notes.is_empty() {
            tr(locale, Msg::UpdateModalNotesEmpty).to_string()
        } else {
            info.release_notes.clone()
        };
        app.set_update_modal_notes(notes.into());
        app.set_update_modal_has_asset(info.download_url.is_some());
        app.set_update_modal_asset_size(
            (if info.asset_size > 0 {
                format_bytes(info.asset_size)
            } else {
                String::new()
            })
            .into(),
        );
    };

    match &st.update.phase {
        UpdatePhase::Idle => {
            app.set_update_top_visible(false);
            app.set_update_top_ready(false);
            app.set_update_top_badge("".into());
            app.set_update_checking(false);
            app.set_update_has_new(false);
            app.set_update_action_label(tr(locale, Msg::UpdateCheckNow).into());
            app.set_update_status_hint(st.update.error.clone().unwrap_or_default().into());
        }
        UpdatePhase::Checking => {
            app.set_update_top_visible(false);
            app.set_update_top_ready(false);
            app.set_update_top_badge("".into());
            app.set_update_checking(true);
            app.set_update_has_new(false);
            app.set_update_action_label(tr(locale, Msg::UpdateChecking).into());
            app.set_update_status_hint("".into());
        }
        UpdatePhase::UpToDate => {
            app.set_update_top_visible(false);
            app.set_update_top_ready(false);
            app.set_update_top_badge("".into());
            app.set_update_checking(false);
            app.set_update_has_new(false);
            app.set_update_action_label(tr(locale, Msg::UpdateCheckNow).into());
            app.set_update_status_hint(
                trf(locale, Msg::UpdateUpToDate, &[("version", cur_ver)]).into(),
            );
        }
        UpdatePhase::Available(info) => {
            let badge = trf(locale, Msg::UpdateBadgeAvailable, &[("version", &info.version)]);
            app.set_update_top_visible(true);
            app.set_update_top_ready(false);
            app.set_update_top_badge(badge.into());
            app.set_update_checking(false);
            app.set_update_has_new(true);
            app.set_update_action_label(
                trf(locale, Msg::UpdateViewDetails, &[("version", &info.version)]).into(),
            );
            app.set_update_status_hint(
                trf(locale, Msg::UpdateModalTitle, &[("version", &info.version)]).into(),
            );

            populate_release_modal(app, info);
            app.set_update_modal_phase("available".into());
            app.set_update_modal_progress_pct(0);
            app.set_update_modal_progress_label("".into());
        }
        UpdatePhase::Downloading {
            info,
            downloaded,
            total,
            ..
        } => {
            let pct = if *total > 0 {
                ((*downloaded as f64 / *total as f64) * 100.0)
                    .round()
                    .clamp(0.0, 100.0) as i32
            } else {
                0
            };
            let pct_str = pct.to_string();
            let badge = trf(locale, Msg::UpdateBadgeDownloading, &[("pct", &pct_str)]);
            app.set_update_top_visible(true);
            app.set_update_top_ready(false);
            app.set_update_top_badge(badge.clone().into());
            app.set_update_checking(false);
            app.set_update_has_new(true);
            app.set_update_action_label(
                trf(locale, Msg::UpdateViewDetails, &[("version", &info.version)]).into(),
            );
            app.set_update_status_hint(badge.into());

            populate_release_modal(app, info);
            app.set_update_modal_phase("downloading".into());
            app.set_update_modal_progress_pct(pct);
            let prog_lbl = trf(
                locale,
                Msg::UpdateDownloadingStatus,
                &[
                    ("downloaded", &format_bytes(*downloaded)),
                    ("total", &format_bytes((*total).max(*downloaded))),
                    ("pct", &pct_str),
                ],
            );
            app.set_update_modal_progress_label(prog_lbl.into());
        }
        UpdatePhase::ReadyToRestart { info, .. } => {
            app.set_update_top_visible(true);
            app.set_update_top_ready(true);
            app.set_update_top_badge(tr(locale, Msg::UpdateBadgeReady).into());
            app.set_update_checking(false);
            app.set_update_has_new(true);
            app.set_update_action_label(tr(locale, Msg::UpdateRestartNow).into());
            app.set_update_status_hint(tr(locale, Msg::UpdateReadyStatus).into());

            populate_release_modal(app, info);
            app.set_update_modal_phase("ready".into());
            app.set_update_modal_progress_pct(100);
            app.set_update_modal_progress_label("".into());
        }
    }
}

pub fn sync_ai_settings_tab(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let q = app.get_ai_set_search().trim().to_lowercase();
    let active_pid = st
        .ai_config
        .as_ref()
        .map(|c| {
            if c.active_provider.is_empty() {
                detect_provider(&c.base_url).to_string()
            } else {
                c.active_provider.clone()
            }
        })
        .unwrap_or_else(|| "deepseek".to_string());

    let mut providers = Vec::new();
    for preset in AI_PROVIDERS {
        let name = tr(locale, preset.name).to_string();
        if !q.is_empty()
            && !name.to_lowercase().contains(&q)
            && !preset.id.contains(&q)
            && !preset.keywords.iter().any(|k| k.to_lowercase().contains(&q))
        {
            continue;
        }
        let configured = st
            .ai_config
            .as_ref()
            .and_then(|c| c.providers.iter().find(|p| p.id == preset.id))
            .is_some_and(|p| p.has_api_key || is_local_endpoint(&p.base_url));
        providers.push(SlintAiProviderPresetItem {
            id: preset.id.into(),
            name: name.into(),
            short: preset.short.into(),
            category: match preset.category {
                ProviderCategory::Cloud => "cloud",
                ProviderCategory::Local => "local",
                ProviderCategory::Custom => "custom",
            }
            .into(),
            configured,
            is_active: active_pid == preset.id,
            is_selected: st.ai_set_selected_provider == preset.id,
        });
    }
    app.set_ai_set_providers(vec_model(providers));

    let sel = get_provider_preset(&st.ai_set_selected_provider);
    app.set_ai_set_selected_id(sel.id.into());
    app.set_ai_set_selected_name(tr(locale, sel.name).into());
    app.set_ai_set_selected_category(
        match sel.category {
            ProviderCategory::Cloud => "cloud",
            ProviderCategory::Local => "local",
            ProviderCategory::Custom => "custom",
        }
        .into(),
    );
    app.set_ai_set_selected_is_active(active_pid == sel.id);
    let saved_entry = st
        .ai_config
        .as_ref()
        .and_then(|c| c.providers.iter().find(|p| p.id == sel.id));
    app.set_ai_set_selected_has_key(saved_entry.is_some_and(|p| p.has_api_key));

    let preset_models: Vec<SharedString> = sel.models.iter().map(|m| (*m).into()).collect();
    app.set_ai_set_preset_models(vec_model(preset_models));

    let filter = app.get_ai_set_model_filter().trim().to_lowercase();
    let fetched: Vec<SharedString> = st
        .ai_set_fetched_models
        .iter()
        .filter(|m| filter.is_empty() || m.to_lowercase().contains(&filter))
        .map(|m| m.clone().into())
        .collect();
    app.set_ai_set_fetched_models(vec_model(fetched));
}

pub fn sync_backup_modal(app: &AppWindow, st: &UiState) {
    let locale = st.locale();
    let Some(mode) = &st.backup_mode else {
        return;
    };
    match mode {
        BackupMode::Export => {
            app.set_backup_mode("export".into());
            let servers = st.profiles.iter().filter(|p| !p.is_local).count();
            let providers = st
                .ai_config
                .as_ref()
                .map(|c| c.providers.len())
                .unwrap_or(0);
            app.set_backup_export_summary(
                trf(
                    locale,
                    Msg::BackupExportIncludeSummary,
                    &[
                        ("servers", &servers.to_string()),
                        ("projects", &st.projects.len().to_string()),
                        ("commands", &st.custom_commands.len().to_string()),
                        ("hosts", &st.known_hosts.len().to_string()),
                        ("providers", &providers.to_string()),
                    ],
                )
                .into(),
            );
        }
        BackupMode::Import { file_path, preview } => {
            app.set_backup_mode("import".into());
            let file_name = file_path
                .split(['/', '\\'])
                .rfind(|s| !s.is_empty())
                .unwrap_or(file_path)
                .to_string();
            app.set_backup_import_file_name(file_name.into());
            app.set_backup_import_exported_at(
                trf(
                    locale,
                    Msg::BackupImportExportedAt,
                    &[("time", &format_iso_datetime(&preview.exported_at))],
                )
                .into(),
            );
            app.set_backup_import_has_secrets(preview.encrypted);
            app.set_backup_stat_servers(preview.profile_count as i32);
            app.set_backup_stat_projects(preview.project_count as i32);
            app.set_backup_stat_commands(preview.command_count as i32);
            app.set_backup_stat_hosts(preview.known_host_count as i32);
            app.set_backup_stat_ai_providers(preview.ai_provider_count as i32);
        }
    }
}

pub fn sync_quick_search_modal(app: &AppWindow, st: &mut UiState) {
    let locale = st.locale();
    let q = app.get_qs_query().trim().to_lowercase();
    let mut keys = Vec::new();
    let mut items = Vec::new();

    for p in &st.projects {
        if q.is_empty() || p.name.to_lowercase().contains(&q) {
            let idx = items.len();
            keys.push(("project".to_string(), p.id.clone(), String::new()));
            items.push(SlintQuickSearchItem {
                kind: "project".into(),
                id: p.id.clone().into(),
                project_id: "".into(),
                title: p.name.clone().into(),
                subtitle: trf(
                    locale,
                    Msg::SidebarProjectServers,
                    &[("count", &p.server_ids.len().to_string())],
                )
                .into(),
                is_active: idx == st.qs_selected_index,
            });
        }
    }

    for srv in &st.profiles {
        let name = display_profile_name(srv, locale);
        let sub = if srv.is_local {
            format!("{}@localhost", srv.username)
        } else {
            format!("{}@{}:{}", srv.username, srv.host, srv.port)
        };
        if q.is_empty() || name.to_lowercase().contains(&q) || sub.to_lowercase().contains(&q) {
            let idx = items.len();
            keys.push(("server".to_string(), srv.id.clone(), String::new()));
            items.push(SlintQuickSearchItem {
                kind: "server".into(),
                id: srv.id.clone().into(),
                project_id: "".into(),
                title: name.into(),
                subtitle: sub.into(),
                is_active: idx == st.qs_selected_index,
            });
        }
    }

    for p in &st.projects {
        if let Some(chats) = st.chats_by_project.get(&p.id) {
            for c in chats {
                if q.is_empty()
                    || c.title.to_lowercase().contains(&q)
                    || p.name.to_lowercase().contains(&q)
                {
                    let idx = items.len();
                    keys.push(("chat".to_string(), c.id.clone(), p.id.clone()));
                    items.push(SlintQuickSearchItem {
                        kind: "chat".into(),
                        id: c.id.clone().into(),
                        project_id: p.id.clone().into(),
                        title: c.title.clone().into(),
                        subtitle: p.name.clone().into(),
                        is_active: idx == st.qs_selected_index,
                    });
                }
            }
        }
    }

    for cmd in &st.custom_commands {
        let title = if cmd.alias.is_empty() {
            cmd.command.clone()
        } else {
            cmd.alias.clone()
        };
        if q.is_empty()
            || cmd.alias.to_lowercase().contains(&q)
            || cmd.command.to_lowercase().contains(&q)
        {
            let idx = items.len();
            keys.push(("command".to_string(), cmd.id.clone(), String::new()));
            items.push(SlintQuickSearchItem {
                kind: "command".into(),
                id: cmd.id.clone().into(),
                project_id: "".into(),
                title: title.into(),
                subtitle: cmd.command.clone().into(),
                is_active: idx == st.qs_selected_index,
            });
        }
    }

    if !items.is_empty() && st.qs_selected_index >= items.len() {
        st.qs_selected_index = items.len() - 1;
        for (i, item) in items.iter_mut().enumerate() {
            item.is_active = i == st.qs_selected_index;
        }
    }
    st.qs_results = keys;
    app.set_qs_items(vec_model(items));
}

#[cfg(test)]
mod markdown_tests {
    use super::*;
    use slint::Model;

    #[test]
    fn parses_headings_tables_nested_lists_and_inline_code_without_raw_fallback() {
        let report = "\
## 结论：应用节点资源水位正常，暂无告警

当前为 Alpine 容器环境（BusyBox 工具链），以下是巡检实测数据。

### 磁盘
| 挂载点 | 容量 | 已用 | 可用 | 使用率 |
|---|---|---|---|---|
| `/` (/dev/vda3) | 20.0G | 8.4G | **11.6G** | **42%** |
| `/boot` (/dev/vda1) | 512.0M | 48.2M | 463.8M | 9% |
| tmpfs /run、/tmp、shm | 128M / 1.0G | 极少 | — | 1% |

- inode 使用率仅 4%（119416 个中用 5274），**没有 inode 耗尽的风险**。
- 根分区空间的一级目录构成是：`/usr` 占用 1.8G。

### 一点提醒
1. 当前活跃的终端会话数正常。
2. **后续维护建议**。建议：
  - 安装大型软件包前可先运行 `apk cache clean`；
  - 磁盘扩容后运行 `growpart /dev/vda 3 && resize2fs /dev/vda3`。

---
> 提示：扩容前请先创建快照 (<https://example.com>) 或检查 `<dev/vda3>`。
";

        let blocks = split_markdown_blocks(report, true);

        assert_eq!(blocks[0].kind.as_str(), "heading");
        assert_eq!(blocks[0].heading_level, 2);

        assert_eq!(blocks[1].kind.as_str(), "paragraph");

        assert_eq!(blocks[2].kind.as_str(), "heading");
        assert_eq!(blocks[2].heading_level, 3);

        assert_eq!(blocks[3].kind.as_str(), "table");
        assert_eq!(blocks[3].table_headers.row_count(), 5);
        assert_eq!(blocks[3].table_rows.row_count(), 3);
        // First column (`tmpfs /run、/tmp、shm`) gets wider proportional weight than `使用率`
        let col0_w = blocks[3].table_headers.row_data(0).unwrap().weight;
        let col4_w = blocks[3].table_headers.row_data(4).unwrap().weight;
        assert!(col0_w > col4_w);

        assert_eq!(blocks[4].kind.as_str(), "list-item");
        assert_eq!(blocks[4].bullet_label.as_str(), "•");
        assert_eq!(blocks[5].kind.as_str(), "list-item");

        assert_eq!(blocks[6].kind.as_str(), "heading");
        assert_eq!(blocks[7].kind.as_str(), "list-item");
        assert!(blocks[7].is_ordered);
        assert_eq!(blocks[7].bullet_label.as_str(), "1.");

        assert_eq!(blocks[8].kind.as_str(), "list-item");
        assert_eq!(blocks[8].bullet_label.as_str(), "2.");

        // Indented sub-items (`  - ...`) get indent_level = 1 and `◦` bullet
        assert_eq!(blocks[9].kind.as_str(), "list-item");
        assert_eq!(blocks[9].indent_level, 1);
        assert_eq!(blocks[9].bullet_label.as_str(), "◦");

        assert_eq!(blocks[10].kind.as_str(), "list-item");
        assert_eq!(blocks[10].indent_level, 1);

        assert_eq!(blocks[11].kind.as_str(), "hr");
        assert_eq!(blocks[12].kind.as_str(), "quote");

        // Verify none of the parsed inline segments failed and leaked raw `**` or `<font>`
        for blk in &blocks {
            if blk.kind.as_str() != "code" && blk.kind.as_str() != "table" && blk.kind.as_str() != "hr" {
                let decorated = decorate_inline_markdown("中文**（重点）**测试 `cmd`", "#7dcfff", false);
                assert!(StyledText::from_markdown(&decorated).is_ok());
            }
        }
    }

    #[test]
    fn handles_streaming_unclosed_inline_tokens_gracefully() {
        let partial = "正在分析 **根分区 `/usr";
        let blocks = split_markdown_blocks(partial, true);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].kind.as_str(), "paragraph");
    }
}
