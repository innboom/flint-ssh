use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use slint::ComponentHandle;
use uuid::Uuid;

use crate::error::AppError;
use crate::events::EventSink;
use crate::i18n::{translate_error, tr, trf, Locale, Msg};
use crate::models::{FileContent, SftpEntry, TransferProgress, TransferStatus};
use crate::ssh::sftp::{encode_editable_text, SftpDirListing};
use crate::ui::render;
use crate::ui::state::{
    AppWindow, ConfirmAction, FileEditorState, SessionTabState, SlintSftpTreeNode,
    TextPromptAction, UiMsg, UiState,
};

fn parent_dir(path: &str) -> String {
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

fn base_name(path: &str) -> &str {
    path.split(['/', '\\'])
        .rfind(|s| !s.is_empty())
        .unwrap_or(path)
}

fn shell_quote_single(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

fn get_ancestor_paths(target_path: &str) -> Vec<String> {
    let clean = target_path.trim();
    if clean.is_empty() || clean == "/" {
        return vec!["/".to_string()];
    }
    let parts: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
    let mut result = vec!["/".to_string()];
    let mut acc = String::new();
    for part in parts {
        acc.push('/');
        acc.push_str(part);
        result.push(acc.clone());
    }
    result
}

pub fn flatten_tree_nodes(tab: &SessionTabState, locale: Locale) -> Vec<SlintSftpTreeNode> {
    let mut out = Vec::new();
    let home_root = if tab.home_dir.is_empty() {
        "/".to_string()
    } else {
        tab.home_dir.clone()
    };
    // Render home first if different from "/" so Windows drive / user home works nicely too
    if home_root != "/" && !home_root.starts_with('/') {
        push_tree_subtree(tab, &home_root, &home_root, 0, locale, &mut out, &mut HashSet::new());
    } else {
        push_tree_subtree(
            tab,
            "/",
            tr(locale, Msg::TreeRoot),
            0,
            locale,
            &mut out,
            &mut HashSet::new(),
        );
    }
    out
}

fn push_tree_subtree(
    tab: &SessionTabState,
    path: &str,
    display_name: &str,
    depth: i32,
    locale: Locale,
    out: &mut Vec<SlintSftpTreeNode>,
    visited: &mut HashSet<String>,
) {
    if !visited.insert(path.to_string()) || depth > 24 {
        return;
    }
    let expanded = tab.sftp_tree.expanded_paths.contains(path);
    let loading = tab.sftp_tree.loading_paths.contains(path);
    let error = tab
        .sftp_tree
        .error_paths
        .get(path)
        .cloned()
        .unwrap_or_default();
    let is_current = tab.current_path == path;
    let is_root = path == "/";
    let is_home = !tab.home_dir.is_empty() && tab.home_dir == path;

    out.push(SlintSftpTreeNode {
        path: path.to_string().into(),
        name: display_name.to_string().into(),
        depth,
        expanded,
        loading,
        error: error.into(),
        is_current,
        is_root,
        is_home,
    });

    if !expanded {
        return;
    }
    if let Some(children) = tab.sftp_tree.children_map.get(path) {
        for child in children {
            if !child.is_dir {
                continue;
            }
            if !tab.sftp_show_hidden && child.name.starts_with('.') {
                continue;
            }
            push_tree_subtree(
                tab,
                &child.path,
                &child.name,
                depth + 1,
                locale,
                out,
                visited,
            );
        }
    }
}

pub fn load_sftp_dir(st: &mut UiState, session_id: String, path: String) {
    if let Some(tab) = st.tab_by_session_mut(&session_id) {
        tab.sftp_loading = true;
        tab.sftp_error = None;
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_sftp_view(&app, st);
    }

    let backend = st.backend.clone();
    let tx = st.ui_tx.clone();
    st.rt.spawn(async move {
        let result = backend.sftp_list_dir(&session_id, &path).await;
        let _ = tx.send(UiMsg::SftpListing {
            session_id,
            path,
            result,
        });
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn fetch_tree_folder(st: &mut UiState, session_id: String, path: String, force: bool) {
    if let Some(tab) = st.tab_by_session_mut(&session_id) {
        if !force && tab.sftp_tree.children_map.contains_key(&path) {
            return;
        }
        if !tab.sftp_tree.loading_paths.insert(path.clone()) {
            return;
        }
        tab.sftp_tree.error_paths.remove(&path);
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_sftp_view(&app, st);
    }

    let backend = st.backend.clone();
    let tx = st.ui_tx.clone();
    st.rt.spawn(async move {
        let result = backend.sftp_list_dir(&session_id, &path).await;
        let _ = tx.send(UiMsg::SftpTreeListing {
            session_id,
            path,
            result,
        });
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn expand_ancestors_for_path(st: &mut UiState, session_id: &str, path: &str) {
    let ancestors = get_ancestor_paths(path);
    let mut to_fetch = Vec::new();
    if let Some(tab) = st.tab_by_session_mut(session_id) {
        for anc in ancestors {
            tab.sftp_tree.expanded_paths.insert(anc.clone());
            if !tab.sftp_tree.children_map.contains_key(&anc) {
                to_fetch.push(anc);
            }
        }
    }
    for anc in to_fetch {
        fetch_tree_folder(st, session_id.to_string(), anc, false);
    }
}

pub fn on_sftp_listing(
    st: &mut UiState,
    session_id: &str,
    _req_path: &str,
    result: Result<SftpDirListing, AppError>,
) {
    let locale = st.locale();
    let resolved_path = {
        let Some(tab) = st.tab_by_session_mut(session_id) else {
            return;
        };
        tab.sftp_loading = false;
        match result {
            Ok(listing) => {
                let p = listing.path.clone();
                let dirs: Vec<SftpEntry> = listing
                    .entries
                    .iter()
                    .filter(|e| e.is_dir)
                    .cloned()
                    .collect();
                tab.sftp_tree.children_map.insert(p.clone(), dirs);
                tab.current_path = p.clone();
                tab.sftp_entries = listing.entries;
                tab.sftp_error = None;
                Some(p)
            }
            Err(err) => {
                tab.sftp_error = Some(translate_error(locale, &err));
                None
            }
        }
    };
    if let Some(p) = resolved_path {
        expand_ancestors_for_path(st, session_id, &p);
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_sftp_view(&app, st);
    }
}

pub fn on_sftp_tree_listing(
    st: &mut UiState,
    session_id: &str,
    path: &str,
    result: Result<SftpDirListing, AppError>,
) {
    let locale = st.locale();
    let Some(tab) = st.tab_by_session_mut(session_id) else {
        return;
    };
    tab.sftp_tree.loading_paths.remove(path);
    match result {
        Ok(listing) => {
            let dirs: Vec<SftpEntry> = listing
                .entries
                .into_iter()
                .filter(|e| e.is_dir)
                .collect();
            tab.sftp_tree
                .children_map
                .insert(path.to_string(), dirs.clone());
            if listing.path != path {
                tab.sftp_tree.children_map.insert(listing.path, dirs);
            }
        }
        Err(err) => {
            tab.sftp_tree
                .error_paths
                .insert(path.to_string(), translate_error(locale, &err));
        }
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_sftp_view(&app, st);
    }
}

pub fn on_sftp_op_done(
    st: &mut UiState,
    session_id: &str,
    refresh_dir: Option<String>,
    error: Option<AppError>,
) {
    if let Some(err) = error {
        let msg = translate_error(st.locale(), &err);
        if let Some(tab) = st.tab_by_session_mut(session_id) {
            tab.sftp_error = Some(msg.clone());
        }
        st.show_toast(msg, true);
    }
    if let Some(dir) = refresh_dir {
        load_sftp_dir(st, session_id.to_string(), dir.clone());
        fetch_tree_folder(st, session_id.to_string(), dir, true);
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_sftp_view(&app, st);
    }
}

pub fn spawn_upload_files(
    st: &UiState,
    session_id: String,
    remote_dir: String,
    local_paths: Vec<String>,
    overwrite: bool,
) {
    let backend = st.backend.clone();
    let tx_outer = st.ui_tx.clone();
    let rt = st.rt.clone();
    for local_path in local_paths {
        let backend = backend.clone();
        let tx = tx_outer.clone();
        let sid = session_id.clone();
        let rdir = remote_dir.clone();
        let transfer_id = Uuid::new_v4().to_string();
        let (sink, mut rx) = EventSink::channel();
        let tx_prog = tx.clone();
        rt.spawn(async move {
            while let Some(prog) = rx.recv().await {
                let _ = tx_prog.send(UiMsg::TransferUpdated(prog));
                let _ = slint::invoke_from_event_loop(|| {});
            }
        });
        rt.spawn(async move {
            let err = backend
                .sftp_upload(&sid, transfer_id, &local_path, &rdir, overwrite, sink)
                .await
                .err();
            let refresh_dir = if err.is_none() { Some(rdir) } else { None };
            let _ = tx.send(UiMsg::SftpOpDone {
                session_id: sid,
                refresh_dir,
                error: err,
            });
            let _ = slint::invoke_from_event_loop(|| {});
        });
    }
}

pub fn on_upload_existing_check(
    st: &mut UiState,
    session_id: String,
    remote_dir: String,
    local_paths: Vec<String>,
    conflicts: Vec<String>,
) {
    let locale = st.locale();
    if conflicts.is_empty() {
        spawn_upload_files(st, session_id, remote_dir, local_paths, false);
        return;
    }
    let name = conflicts.join(", ");
    st.confirm_state = Some(ConfirmAction::SftpOverwriteUpload {
        session_id,
        local_paths,
        remote_dir,
    });
    if let Some(app) = st.weak.upgrade() {
        app.set_confirm_title(tr(locale, Msg::SftpOverwriteTitle).into());
        app.set_confirm_description(
            trf(locale, Msg::SftpOverwriteDescription, &[("name", &name)]).into(),
        );
        app.set_confirm_label(tr(locale, Msg::SftpOverwriteConfirm).into());
        app.set_confirm_danger(true);
        app.set_confirm_busy(false);
        app.set_active_prompt_kind("confirm".into());
    }
}

pub fn on_transfer_updated(st: &mut UiState, progress: TransferProgress) {
    if let Some(pos) = st
        .transfers
        .iter()
        .position(|t| t.transfer_id == progress.transfer_id)
    {
        st.transfers[pos] = progress;
    } else {
        st.transfers.push(progress);
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_transfers(&app, st);
    }
}

fn count_lines_and_encoded_bytes(text: &str, line_ending: &str) -> (usize, u64) {
    let newlines = text.as_bytes().iter().filter(|&&b| b == b'\n').count();
    let lines = if text.is_empty() { 1 } else { newlines + 1 };
    let bytes = if line_ending.eq_ignore_ascii_case("crlf") {
        let cr_count = text.as_bytes().iter().filter(|&&b| b == b'\r').count();
        (text.len() + newlines.saturating_sub(cr_count)) as u64
    } else {
        text.len() as u64
    };
    (lines, bytes)
}

/// Case-insensitive substring search returning valid UTF-8 `(start, end)` byte offsets.
pub fn find_case_insensitive_ranges(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();

    if needle.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle.as_bytes();
        let nlen = n.len();
        if nlen > h.len() {
            return matches;
        }
        let mut i = 0;
        while i + nlen <= h.len() {
            if h[i..i + nlen].eq_ignore_ascii_case(n) {
                matches.push((i, i + nlen));
                i += nlen;
            } else {
                i += 1;
            }
        }
        return matches;
    }

    let needle_lower: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
    if needle_lower.is_empty() {
        return matches;
    }
    let char_offsets: Vec<(usize, char)> = haystack.char_indices().collect();
    let mut idx = 0;
    while idx < char_offsets.len() {
        let start_byte = char_offsets[idx].0;
        let mut n_pos = 0;
        let mut cur = idx;
        let mut matched_end_byte = None;

        while cur < char_offsets.len() && n_pos < needle_lower.len() {
            let ch = char_offsets[cur].1;
            let mut ok = true;
            for lc in ch.to_lowercase() {
                if n_pos >= needle_lower.len() || needle_lower[n_pos] != lc {
                    ok = false;
                    break;
                }
                n_pos += 1;
            }
            if !ok {
                break;
            }
            cur += 1;
            if n_pos == needle_lower.len() {
                let end_byte = if cur < char_offsets.len() {
                    char_offsets[cur].0
                } else {
                    haystack.len()
                };
                matched_end_byte = Some((cur, end_byte));
                break;
            }
        }

        if let Some((next_idx, end_byte)) = matched_end_byte {
            matches.push((start_byte, end_byte));
            idx = next_idx.max(idx + 1);
        } else {
            idx += 1;
        }
    }

    matches
}

pub fn open_file_in_editor(st: &mut UiState, session_id: String, path: String) {
    let server_title = st
        .tabs
        .iter()
        .find(|t| t.session_id == session_id)
        .map(|t| t.title.clone())
        .unwrap_or_default();
    let file_name = base_name(&path).to_string();

    st.next_seq += 1;
    let request_id = st.next_seq;

    st.file_editor = Some(FileEditorState {
        request_id,
        session_id: session_id.clone(),
        server_title,
        path: path.clone(),
        file_name,
        saved_content: String::new(),
        saved_line_ending: "lf".to_string(),
        line_ending: "lf".to_string(),
        lossy_decoded: false,
        has_loaded_once: false,
        dirty: false,
        loading: true,
        saving: false,
        error: None,
        line_count: 1,
        byte_len: 0,
        find_open: false,
        find_matches: Vec::new(),
        find_index: 0,
        find_jumped: false,
    });
    st.active_modal = Some("file-editor".to_string());

    if let Some(app) = st.weak.upgrade() {
        app.set_editor_content("".into());
        app.set_editor_find_query("".into());
        app.invoke_reset_editor_scroll();
        app.set_active_modal("file-editor".into());
        render::sync_file_editor_modal(&app, st);
    }

    spawn_editor_read(st, request_id, session_id, path);
}

pub fn reload_editor_file(st: &mut UiState) {
    st.next_seq += 1;
    let req_id = st.next_seq;
    let Some((session_id, path)) = st.file_editor.as_mut().map(|ed| {
        ed.request_id = req_id;
        ed.loading = true;
        ed.saving = false;
        ed.error = None;
        (ed.session_id.clone(), ed.path.clone())
    }) else {
        return;
    };

    if let Some(app) = st.weak.upgrade() {
        render::sync_file_editor_modal(&app, st);
    }
    spawn_editor_read(st, req_id, session_id, path);
}

fn spawn_editor_read(st: &UiState, request_id: u64, session_id: String, path: String) {
    let backend = st.backend.clone();
    let tx = st.ui_tx.clone();
    st.rt.spawn(async move {
        let result = backend.sftp_read_file(&session_id, &path).await;
        let _ = tx.send(UiMsg::SftpFileLoaded {
            request_id,
            session_id,
            path,
            result,
        });
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn on_sftp_file_created(
    st: &mut UiState,
    session_id: String,
    parent_dir: String,
    result: Result<String, AppError>,
) {
    match result {
        Ok(created_path) => {
            load_sftp_dir(st, session_id.clone(), parent_dir);
            open_file_in_editor(st, session_id, created_path);
        }
        Err(err) => {
            let msg = translate_error(st.locale(), &err);
            if let Some(tab) = st.tab_by_session_mut(&session_id) {
                tab.sftp_error = Some(msg.clone());
            }
            st.show_toast(msg, true);
            if let Some(app) = st.weak.upgrade() {
                render::sync_sftp_view(&app, st);
            }
        }
    }
}

pub fn on_sftp_file_loaded(
    st: &mut UiState,
    request_id: u64,
    _session_id: &str,
    _req_path: &str,
    result: Result<FileContent, AppError>,
) {
    if st.active_modal.as_deref() != Some("file-editor") {
        return;
    }
    let Some(matches_req) = st
        .file_editor
        .as_ref()
        .map(|ed| ed.request_id == request_id)
    else {
        return;
    };
    if !matches_req {
        return;
    }

    let locale = st.locale();
    match result {
        Ok(fc) => {
            let query = st
                .weak
                .upgrade()
                .map(|app| app.get_editor_find_query().to_string())
                .unwrap_or_default();
            let (line_count, byte_len) = count_lines_and_encoded_bytes(&fc.content, &fc.line_ending);
            let find_matches = if !query.is_empty() {
                find_case_insensitive_ranges(&fc.content, &query)
            } else {
                Vec::new()
            };

            if let Some(ed) = st.file_editor.as_mut() {
                ed.path = fc.path.clone();
                ed.file_name = base_name(&fc.path).to_string();
                ed.saved_content = fc.content.clone();
                ed.saved_line_ending = fc.line_ending.clone();
                ed.line_ending = fc.line_ending;
                ed.lossy_decoded = fc.lossy_decoded;
                ed.has_loaded_once = true;
                ed.dirty = false;
                ed.loading = false;
                ed.saving = false;
                ed.error = None;
                ed.line_count = line_count;
                ed.byte_len = byte_len.max(fc.size);
                ed.find_matches = find_matches;
                ed.find_index = 0;
                ed.find_jumped = false;
            }

            if let Some(app) = st.weak.upgrade() {
                app.set_editor_content(fc.content.into());
                app.invoke_reset_editor_scroll();
                render::sync_file_editor_modal(&app, st);
                app.invoke_focus_file_editor();
            }
        }
        Err(err) => {
            let msg = translate_error(locale, &err);
            let had_loaded = st
                .file_editor
                .as_ref()
                .is_some_and(|ed| ed.has_loaded_once);

            if !had_loaded {
                st.file_editor = None;
                st.active_modal = None;
                if let Some(app) = st.weak.upgrade() {
                    app.set_active_modal("".into());
                }
                st.show_toast(msg, true);
            } else {
                if let Some(ed) = st.file_editor.as_mut() {
                    ed.loading = false;
                    ed.error = Some(msg);
                }
                if let Some(app) = st.weak.upgrade() {
                    render::sync_file_editor_modal(&app, st);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn on_sftp_file_saved(
    st: &mut UiState,
    request_id: u64,
    session_id: &str,
    path: &str,
    saved_text: String,
    saved_line_ending: String,
    byte_len: u64,
    error: Option<AppError>,
) {
    let locale = st.locale();

    if let Some(err) = error {
        let msg = translate_error(locale, &err);
        if let Some(ed) = st.file_editor.as_mut() {
            if ed.request_id == request_id {
                ed.saving = false;
                ed.error = Some(msg.clone());
            }
        }
        if let Some(app) = st.weak.upgrade() {
            render::sync_file_editor_modal(&app, st);
        }
        st.show_toast(msg, true);
        return;
    }

    let mut saved_file_name = base_name(path).to_string();
    if let Some(ed) = st.file_editor.as_mut() {
        if ed.session_id == session_id && ed.path == path {
            saved_file_name = ed.file_name.clone();
            ed.saving = false;
            ed.error = None;
            ed.lossy_decoded = false;
            ed.saved_content = saved_text;
            ed.saved_line_ending = saved_line_ending;
            if let Some(app) = st.weak.upgrade() {
                let current_text = app.get_editor_content();
                let (lines, cur_bytes) =
                    count_lines_and_encoded_bytes(current_text.as_str(), &ed.line_ending);
                ed.dirty = current_text.as_str() != ed.saved_content
                    || ed.line_ending != ed.saved_line_ending;
                ed.line_count = lines;
                ed.byte_len = if ed.dirty { cur_bytes } else { byte_len };
            } else {
                ed.dirty = false;
                ed.byte_len = byte_len;
            }
        }
    }

    if let Some(app) = st.weak.upgrade() {
        render::sync_file_editor_modal(&app, st);
    }

    st.show_toast(
        trf(locale, Msg::EditorSavedToast, &[("name", &saved_file_name)]),
        false,
    );

    // Refresh SFTP directory listing if the edited file lives in the tab's current directory
    let dir_to_refresh = st.tabs.iter().find_map(|t| {
        if t.session_id == session_id && t.current_path == parent_dir(path) {
            Some(t.current_path.clone())
        } else {
            None
        }
    });
    if let Some(dir) = dir_to_refresh {
        load_sftp_dir(st, session_id.to_string(), dir);
    }
}

fn select_current_find_match(app: &AppWindow, st: &UiState) {
    let Some(ed) = &st.file_editor else {
        return;
    };
    if ed.find_matches.is_empty() {
        return;
    }
    let (start, end) = ed.find_matches[ed.find_index % ed.find_matches.len()];
    if let (Ok(s), Ok(e)) = (i32::try_from(start), i32::try_from(end)) {
        app.invoke_select_editor_range(s, e);
    }
}

pub fn bind(app: &AppWindow, state: &Rc<RefCell<UiState>>) {
    // Navigate omnibox
    {
        let st = state.clone();
        app.on_sftp_navigate(move |path| {
            let mut s = st.borrow_mut();
            let Some(sid) = s.active_tab().map(|t| t.session_id.clone()) else {
                return;
            };
            let target = if path.trim().is_empty() {
                "/".to_string()
            } else {
                path.trim().to_string()
            };
            load_sftp_dir(&mut s, sid, target);
        });
    }

    {
        let st = state.clone();
        app.on_sftp_go_up(move || {
            let mut s = st.borrow_mut();
            let Some((sid, cur)) = s
                .active_tab()
                .map(|t| (t.session_id.clone(), t.current_path.clone()))
            else {
                return;
            };
            let next = parent_dir(&cur);
            load_sftp_dir(&mut s, sid, next);
        });
    }

    {
        let st = state.clone();
        app.on_sftp_go_home(move || {
            let mut s = st.borrow_mut();
            let Some((sid, home)) = s.active_tab().map(|t| {
                (
                    t.session_id.clone(),
                    if t.home_dir.is_empty() {
                        "/".to_string()
                    } else {
                        t.home_dir.clone()
                    },
                )
            }) else {
                return;
            };
            load_sftp_dir(&mut s, sid, home);
        });
    }

    {
        let st = state.clone();
        app.on_sftp_refresh(move || {
            let mut s = st.borrow_mut();
            let Some((sid, cur)) = s
                .active_tab()
                .map(|t| (t.session_id.clone(), t.current_path.clone()))
            else {
                return;
            };
            load_sftp_dir(&mut s, sid, cur);
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_sftp_toggle_tree(move || {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                tab.sftp_show_tree = !tab.sftp_show_tree;
            }
            if let Some(app) = weak.upgrade() {
                render::sync_sftp_view(&app, &s);
            }
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_sftp_toggle_hidden(move || {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                tab.sftp_show_hidden = !tab.sftp_show_hidden;
            }
            if let Some(app) = weak.upgrade() {
                render::sync_sftp_view(&app, &s);
            }
        });
    }

    {
        let st = state.clone();
        app.on_sftp_refresh_tree(move || {
            let mut s = st.borrow_mut();
            let Some((sid, expanded)) = s.active_tab_mut().map(|t| {
                t.sftp_tree.children_map.clear();
                (
                    t.session_id.clone(),
                    t.sftp_tree.expanded_paths.iter().cloned().collect::<Vec<_>>(),
                )
            }) else {
                return;
            };
            for path in expanded {
                fetch_tree_folder(&mut s, sid.clone(), path, true);
            }
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_sftp_toggle_tree_node(move |path| {
            let mut s = st.borrow_mut();
            let path = path.to_string();
            let Some((sid, expanded_now)) = s.active_tab_mut().map(|t| {
                let expanded_now = if t.sftp_tree.expanded_paths.contains(&path) {
                    t.sftp_tree.expanded_paths.remove(&path);
                    false
                } else {
                    t.sftp_tree.expanded_paths.insert(path.clone());
                    true
                };
                (t.session_id.clone(), expanded_now)
            }) else {
                return;
            };
            if expanded_now {
                fetch_tree_folder(&mut s, sid, path, false);
            }
            if let Some(app) = weak.upgrade() {
                render::sync_sftp_view(&app, &s);
            }
        });
    }

    {
        let st = state.clone();
        app.on_sftp_select_tree_node(move |path| {
            let mut s = st.borrow_mut();
            let Some(sid) = s.active_tab().map(|t| t.session_id.clone()) else {
                return;
            };
            load_sftp_dir(&mut s, sid, path.to_string());
        });
    }

    {
        let st = state.clone();
        app.on_sftp_cd_in_terminal(move |path| {
            let s = st.borrow();
            let Some(tab) = s.active_tab() else {
                return;
            };
            if tab.status == "disconnected" {
                return;
            }
            let sid = tab.session_id.clone();
            let tid = tab.active_terminal_id.clone();
            let cmd = format!("cd {}\r", shell_quote_single(path.as_str()));
            let backend = s.backend.clone();
            s.rt.spawn(async move {
                let _ = backend.ssh_write(&sid, &tid, cmd.into_bytes()).await;
            });
            if let Some(app) = s.weak.upgrade() {
                app.invoke_focus_terminal_view();
            }
        });
    }

    // Upload files
    {
        let st = state.clone();
        app.on_sftp_upload(move || {
            let s = st.borrow();
            let Some(tab) = s.active_tab() else {
                return;
            };
            let sid = tab.session_id.clone();
            let remote_dir = tab.current_path.clone();
            let title = trf(s.locale(), Msg::SftpUploadTitle, &[("path", &remote_dir)]);
            let existing: HashSet<String> = tab.sftp_entries.iter().map(|e| e.name.clone()).collect();
            let tx = s.ui_tx.clone();
            s.rt.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title(&title)
                    .pick_files()
                    .await;
                let Some(files) = picked else {
                    return;
                };
                let local_paths: Vec<String> = files
                    .into_iter()
                    .map(|f| f.path().to_string_lossy().to_string())
                    .collect();
                if local_paths.is_empty() {
                    return;
                }
                let conflicts: Vec<String> = local_paths
                    .iter()
                    .filter_map(|p| {
                        let name = base_name(p).to_string();
                        if existing.contains(&name) {
                            Some(name)
                        } else {
                            None
                        }
                    })
                    .collect();
                let _ = tx.send(UiMsg::SftpUploadExistingCheck {
                    session_id: sid,
                    remote_dir,
                    local_paths,
                    conflicts,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        });
    }

    // Download entry helper
    let start_download = {
        let st = state.clone();
        move |entry: crate::ui::state::SlintSftpEntry| {
            let s = st.borrow();
            let Some(sid) = s.active_tab().map(|t| t.session_id.clone()) else {
                return;
            };
            let name = entry.name.to_string();
            let remote_path = entry.path.to_string();
            let title = trf(s.locale(), Msg::SftpSaveTitle, &[("name", &name)]);
            let backend = s.backend.clone();
            let tx = s.ui_tx.clone();
            let rt = s.rt.clone();
            rt.spawn(async move {
                let saved = rfd::AsyncFileDialog::new()
                    .set_title(&title)
                    .set_file_name(&name)
                    .save_file()
                    .await;
                let Some(file) = saved else {
                    return;
                };
                let local_path = file.path().to_string_lossy().to_string();
                let transfer_id = Uuid::new_v4().to_string();
                let (sink, mut rx) = EventSink::channel();
                let tx_prog = tx.clone();
                tokio::spawn(async move {
                    while let Some(prog) = rx.recv().await {
                        let _ = tx_prog.send(UiMsg::TransferUpdated(prog));
                        let _ = slint::invoke_from_event_loop(|| {});
                    }
                });
                if let Err(err) = backend
                    .sftp_download(&sid, transfer_id, &remote_path, &local_path, sink)
                    .await
                {
                    let _ = tx.send(UiMsg::SftpOpDone {
                        session_id: sid,
                        refresh_dir: None,
                        error: Some(err),
                    });
                    let _ = slint::invoke_from_event_loop(|| {});
                }
            });
        }
    };

    {
        let st = state.clone();
        app.on_sftp_entry_double_clicked(move |entry| {
            let mut s = st.borrow_mut();
            let Some(sid) = s.active_tab().map(|t| t.session_id.clone()) else {
                return;
            };
            if entry.is_dir {
                load_sftp_dir(&mut s, sid, entry.path.to_string());
            } else {
                open_file_in_editor(&mut s, sid, entry.path.to_string());
            }
        });
    }
    {
        let st = state.clone();
        app.on_sftp_edit(move |entry| {
            if entry.is_dir {
                return;
            }
            let mut s = st.borrow_mut();
            let Some(sid) = s.active_tab().map(|t| t.session_id.clone()) else {
                return;
            };
            open_file_in_editor(&mut s, sid, entry.path.to_string());
        });
    }
    {
        let dl = start_download;
        app.on_sftp_download(move |entry| {
            dl(entry);
        });
    }

    // Create new empty file & open in editor
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_sftp_create_file(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some((sid, cur)) = s
                .active_tab()
                .map(|t| (t.session_id.clone(), t.current_path.clone()))
            else {
                return;
            };
            s.text_prompt_state = Some(TextPromptAction::SftpCreateFile {
                session_id: sid,
                parent_dir: cur.clone(),
            });
            if let Some(app) = weak.upgrade() {
                app.set_text_prompt_title(tr(locale, Msg::SftpNewFileTitle).into());
                app.set_text_prompt_description(
                    trf(locale, Msg::SftpNewFileDescription, &[("path", &cur)]).into(),
                );
                app.set_text_prompt_field_label(tr(locale, Msg::SftpNewFileNameLabel).into());
                app.set_text_prompt_confirm_label(tr(locale, Msg::SftpNewFileConfirm).into());
                app.set_text_prompt_error("".into());
                app.set_text_prompt_value("".into());
                app.set_active_prompt_kind("text".into());
                app.invoke_focus_text_prompt();
            }
        });
    }

    // Mkdir
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_sftp_mkdir(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some((sid, cur)) = s
                .active_tab()
                .map(|t| (t.session_id.clone(), t.current_path.clone()))
            else {
                return;
            };
            s.text_prompt_state = Some(TextPromptAction::SftpMkdir {
                session_id: sid,
                parent_dir: cur.clone(),
            });
            if let Some(app) = weak.upgrade() {
                app.set_text_prompt_title(tr(locale, Msg::SftpMkdirTitle).into());
                app.set_text_prompt_description(
                    trf(locale, Msg::SftpMkdirDescription, &[("path", &cur)]).into(),
                );
                app.set_text_prompt_field_label(tr(locale, Msg::SftpMkdirNameLabel).into());
                app.set_text_prompt_confirm_label(tr(locale, Msg::SftpMkdirConfirm).into());
                app.set_text_prompt_error("".into());
                app.set_text_prompt_value("".into());
                app.set_active_prompt_kind("text".into());
                app.invoke_focus_text_prompt();
            }
        });
    }

    // Rename
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_sftp_rename(move |entry| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(sid) = s.active_tab().map(|t| t.session_id.clone()) else {
                return;
            };
            let old_name = entry.name.to_string();
            s.text_prompt_state = Some(TextPromptAction::SftpRename {
                session_id: sid,
                old_path: entry.path.to_string(),
            });
            if let Some(app) = weak.upgrade() {
                app.set_text_prompt_title(tr(locale, Msg::SftpRename).into());
                app.set_text_prompt_description(
                    trf(locale, Msg::SftpRenameDescription, &[("name", &old_name)]).into(),
                );
                app.set_text_prompt_field_label(tr(locale, Msg::SftpRenameNameLabel).into());
                app.set_text_prompt_confirm_label(tr(locale, Msg::SftpRenameConfirm).into());
                app.set_text_prompt_error("".into());
                app.set_text_prompt_value(old_name.into());
                app.set_active_prompt_kind("text".into());
                app.invoke_focus_text_prompt();
            }
        });
    }

    // Delete
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_sftp_delete(move |entry| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(sid) = s.active_tab().map(|t| t.session_id.clone()) else {
                return;
            };
            let path = entry.path.to_string();
            let is_dir = entry.is_dir;
            s.confirm_state = Some(ConfirmAction::SftpDelete {
                session_id: sid,
                path: path.clone(),
                is_dir,
            });
            let note = tr(
                locale,
                if is_dir {
                    Msg::SftpDeleteDirNote
                } else {
                    Msg::SftpDeleteFileNote
                },
            );
            if let Some(app) = weak.upgrade() {
                app.set_confirm_title(
                    tr(
                        locale,
                        if is_dir {
                            Msg::SftpDeleteDirTitle
                        } else {
                            Msg::SftpDeleteFileTitle
                        },
                    )
                    .into(),
                );
                app.set_confirm_description(
                    trf(
                        locale,
                        Msg::SftpDeleteDescription,
                        &[("path", &path), ("note", note)],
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

    // Transfers
    {
        let st = state.clone();
        app.on_sftp_cancel_transfer(move |tid| {
            let s = st.borrow();
            let tid = tid.to_string();
            let backend = s.backend.clone();
            s.rt.spawn(async move {
                let _ = backend.sftp_cancel_transfer(&tid).await;
            });
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_sftp_clear_finished(move || {
            let mut s = st.borrow_mut();
            s.transfers
                .retain(|t| t.status == TransferStatus::Running);
            if let Some(app) = weak.upgrade() {
                render::sync_transfers(&app, &s);
            }
        });
    }

    // Built-in File Editor Callbacks
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_content_edited(move |txt| {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let query = app.get_editor_find_query().to_string();
            let Some(ed) = s.file_editor.as_mut() else {
                return;
            };
            if ed.loading {
                return;
            }
            let text_ref = txt.as_str();
            let (lines, bytes) = count_lines_and_encoded_bytes(text_ref, &ed.line_ending);
            ed.dirty = text_ref != ed.saved_content || ed.line_ending != ed.saved_line_ending;
            ed.line_count = lines;
            ed.byte_len = bytes;

            if ed.find_open && !query.is_empty() {
                ed.find_matches = find_case_insensitive_ranges(text_ref, &query);
                if ed.find_index >= ed.find_matches.len() {
                    ed.find_index = 0;
                }
                ed.find_jumped = false;
            }

            let dirty = ed.dirty;
            let stats = render::format_editor_stats(locale, ed.line_count, ed.byte_len);
            let total = ed.find_matches.len();
            let idx = ed.find_index;
            let find_open = ed.find_open;

            app.set_editor_dirty(dirty);
            app.set_editor_stats_label(stats.into());
            if find_open {
                let count_label = if query.is_empty() {
                    String::new()
                } else if total == 0 {
                    tr(locale, Msg::EditorFindNoMatches).to_string()
                } else {
                    format!("{} / {}", (idx % total) + 1, total)
                };
                app.set_editor_find_count_label(count_label.into());
                app.set_editor_has_find_matches(total > 0);
            }
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_save(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            s.next_seq += 1;
            let req_id = s.next_seq;

            let current_text = app.get_editor_content().to_string();
            let Some((session_id, path, line_ending)) = s.file_editor.as_mut().and_then(|ed| {
                if ed.loading || ed.saving {
                    return None;
                }
                ed.request_id = req_id;
                ed.saving = true;
                ed.error = None;
                Some((ed.session_id.clone(), ed.path.clone(), ed.line_ending.clone()))
            }) else {
                return;
            };

            render::sync_file_editor_modal(&app, &s);

            let bytes = encode_editable_text(&current_text, &line_ending);
            let byte_len = bytes.len() as u64;
            let backend = s.backend.clone();
            let tx = s.ui_tx.clone();
            s.rt.spawn(async move {
                let error = backend.sftp_write_file(&session_id, &path, &bytes).await.err();
                let _ = tx.send(UiMsg::SftpFileSaved {
                    request_id: req_id,
                    session_id,
                    path,
                    saved_text: current_text,
                    saved_line_ending: line_ending,
                    byte_len,
                    error,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_reload(move || {
            let mut s = st.borrow_mut();
            let locale = s.locale();
            let Some((dirty, saving, file_name)) = s
                .file_editor
                .as_ref()
                .map(|ed| (ed.dirty, ed.saving, ed.file_name.clone()))
            else {
                return;
            };
            if saving {
                return;
            }
            if dirty {
                s.confirm_state = Some(ConfirmAction::DiscardEditorChanges { reload: true });
                if let Some(app) = weak.upgrade() {
                    app.set_confirm_title(tr(locale, Msg::EditorDiscardTitle).into());
                    app.set_confirm_description(
                        trf(locale, Msg::EditorDiscardDescription, &[("name", &file_name)]).into(),
                    );
                    app.set_confirm_label(tr(locale, Msg::EditorDiscardConfirm).into());
                    app.set_confirm_danger(true);
                    app.set_confirm_busy(false);
                    app.set_active_prompt_kind("confirm".into());
                }
                return;
            }
            reload_editor_file(&mut s);
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_toggle_word_wrap(move || {
            let mut s = st.borrow_mut();
            s.editor_word_wrap = !s.editor_word_wrap;
            if let Some(app) = weak.upgrade() {
                app.set_editor_word_wrap(s.editor_word_wrap);
            }
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_change_font_size(move |delta| {
            let mut s = st.borrow_mut();
            s.editor_font_size = (s.editor_font_size + delta).clamp(10, 24);
            if let Some(app) = weak.upgrade() {
                app.set_editor_font_size(s.editor_font_size);
            }
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_toggle_line_ending(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let current_text = app.get_editor_content();
            if let Some(ed) = s.file_editor.as_mut() {
                ed.line_ending = if ed.line_ending == "crlf" {
                    "lf".to_string()
                } else {
                    "crlf".to_string()
                };
                let (lines, bytes) =
                    count_lines_and_encoded_bytes(current_text.as_str(), &ed.line_ending);
                ed.line_count = lines;
                ed.byte_len = bytes;
                ed.dirty = current_text.as_str() != ed.saved_content
                    || ed.line_ending != ed.saved_line_ending;
            }
            render::sync_file_editor_modal(&app, &s);
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_toggle_find(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let mut now_open = false;
            if let Some(ed) = s.file_editor.as_mut() {
                if ed.loading {
                    return;
                }
                ed.find_open = true;
                now_open = true;
                let query = app.get_editor_find_query().to_string();
                if !query.is_empty() {
                    let txt = app.get_editor_content();
                    ed.find_matches = find_case_insensitive_ranges(txt.as_str(), &query);
                    if ed.find_index >= ed.find_matches.len() {
                        ed.find_index = 0;
                    }
                }
            }
            render::sync_file_editor_modal(&app, &s);
            if now_open {
                app.invoke_focus_editor_find();
            }
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_close_find(move || {
            let mut s = st.borrow_mut();
            if let Some(ed) = s.file_editor.as_mut() {
                ed.find_open = false;
            }
            if let Some(app) = weak.upgrade() {
                render::sync_file_editor_modal(&app, &s);
            }
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_find_query_changed(move |query| {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let txt = app.get_editor_content();
            if let Some(ed) = s.file_editor.as_mut() {
                ed.find_matches = find_case_insensitive_ranges(txt.as_str(), query.as_str());
                ed.find_index = 0;
                ed.find_jumped = false;
            }
            render::sync_file_editor_modal(&app, &s);
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_find_next(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let query = app.get_editor_find_query().to_string();
            let txt = app.get_editor_content();
            if let Some(ed) = s.file_editor.as_mut() {
                ed.find_matches = find_case_insensitive_ranges(txt.as_str(), &query);
                if !ed.find_matches.is_empty() {
                    if !ed.find_jumped {
                        ed.find_index %= ed.find_matches.len();
                        ed.find_jumped = true;
                    } else {
                        ed.find_index = (ed.find_index + 1) % ed.find_matches.len();
                    }
                }
            }
            render::sync_file_editor_modal(&app, &s);
            select_current_find_match(&app, &s);
        });
    }

    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_editor_find_prev(move || {
            let mut s = st.borrow_mut();
            let Some(app) = weak.upgrade() else {
                return;
            };
            let query = app.get_editor_find_query().to_string();
            let txt = app.get_editor_content();
            if let Some(ed) = s.file_editor.as_mut() {
                ed.find_matches = find_case_insensitive_ranges(txt.as_str(), &query);
                let len = ed.find_matches.len();
                if len > 0 {
                    if !ed.find_jumped {
                        ed.find_index = len - 1;
                        ed.find_jumped = true;
                    } else {
                        ed.find_index = if ed.find_index == 0 {
                            len - 1
                        } else {
                            ed.find_index - 1
                        };
                    }
                }
            }
            render::sync_file_editor_modal(&app, &s);
            select_current_find_match(&app, &s);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_insensitive_search_returns_exact_utf8_byte_offsets() {
        let text = "2026-12-26 INFO ok\n2026-12-26 Error failed\n中文错误日志 error!";
        let ascii_hits = find_case_insensitive_ranges(text, "error");
        assert_eq!(ascii_hits.len(), 2);
        assert_eq!(&text[ascii_hits[0].0..ascii_hits[0].1], "Error");
        assert_eq!(&text[ascii_hits[1].0..ascii_hits[1].1], "error");

        let cjk_hits = find_case_insensitive_ranges(text, "错误");
        assert_eq!(cjk_hits.len(), 1);
        assert_eq!(&text[cjk_hits[0].0..cjk_hits[0].1], "错误");
    }
}
