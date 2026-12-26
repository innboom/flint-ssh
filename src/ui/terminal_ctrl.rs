use std::cell::RefCell;
use std::rc::Rc;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use slint::ComponentHandle;

use crate::completion::{
    extract_command_context, filter_command_suggestions, merge_commands, parse_command_list,
    seed_commands,
};
use crate::events::EventSink;
use crate::i18n::describe_close_reason;
use crate::models::{TerminalCloseReason, TerminalEvent};
use crate::terminal::{encode_bracketed_paste, encode_key_bytes};
use crate::theme::effective_terminal_config;
use crate::ui::render;
use crate::ui::state::{AppWindow, PaletteState, UiMsg, UiState};

pub fn on_terminal_event(
    st: &mut UiState,
    session_id: &str,
    terminal_id: &str,
    event: TerminalEvent,
) {
    let locale = st.locale();
    let active_tab_id = st.active_tab_id.clone();
    let Some(tab) = st.tab_by_session_mut(session_id) else {
        return;
    };
    let is_active_tab = active_tab_id.as_deref() == Some(tab.tab_id.as_str());
    let active_tid = tab.active_terminal_id.clone();

    let Some(term) = tab
        .terminals
        .iter_mut()
        .find(|t| t.terminal_id == terminal_id)
    else {
        return;
    };

    match event {
        TerminalEvent::Data { data_b64 } => {
            if let Ok(bytes) = BASE64.decode(&data_b64) {
                term.emu.process_bytes(&bytes);
                if is_active_tab && terminal_id == active_tid {
                    st.needs_terminal_redraw = true;
                }
            }
        }
        TerminalEvent::Closed { reason, cause } => {
            let reason_str = match reason {
                TerminalCloseReason::RemoteClosed => "remote_closed",
                TerminalCloseReason::WriteFailed => "write_failed",
            };
            let desc = describe_close_reason(locale, reason_str, cause.as_deref());
            let banner = crate::i18n::trf(
                locale,
                crate::i18n::Msg::TerminalDisconnected,
                &[("reason", &desc)],
            );
            term.emu
                .write_local_banner(&format!("\r\n\x1b[31m[{banner}]\x1b[0m\r\n"));
            term.status = "disconnected".to_string();
            term.emu.disconnected = true;

            // Update tab status if all terminals disconnected
            let all_closed = tab.terminals.iter().all(|t| t.status == "disconnected");
            if all_closed {
                tab.status = "disconnected".to_string();
            }
            if let Some(app) = st.weak.upgrade() {
                render::sync_sidebar(&app, st);
                render::sync_workspace(&app, st);
            }
        }
    }
}

pub fn spawn_terminal_reader(
    st: &UiState,
    session_id: String,
    terminal_id: String,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<TerminalEvent>,
) {
    let tx = st.ui_tx.clone();
    st.rt.spawn(async move {
        while let Some(ev) = rx.recv().await {
            let _ = tx.send(UiMsg::TerminalEvent {
                session_id: session_id.clone(),
                terminal_id: terminal_id.clone(),
                event: ev,
            });
            let _ = slint::invoke_from_event_loop(|| {});
        }
    });
}

fn send_input_bytes(st: &mut UiState, session_id: String, terminal_id: String, bytes: Vec<u8>) {
    if bytes.is_empty() {
        return;
    }
    let text = String::from_utf8_lossy(&bytes).to_string();
    let backend = st.backend.clone();
    let sid_write = session_id.clone();
    let tid_write = terminal_id.clone();
    st.rt.spawn(async move {
        let _ = backend.ssh_write(&sid_write, &tid_write, bytes).await;
    });

    let theme_mode = st.app_theme();
    let term_settings = st.settings.terminal.clone();
    let mut recorded_lines = Vec::new();
    let mut trigger_palette = None;
    if let Some(tab) = st.tabs.iter_mut().find(|t| {
        t.active_terminal_id == terminal_id
            && t.terminals.iter().any(|x| x.terminal_id == terminal_id)
    }) {
        let eff = effective_terminal_config(&term_settings, tab.is_local, theme_mode);
        let tab_session_id = tab.session_id.clone();
        if let Some(term) = tab
            .terminals
            .iter_mut()
            .find(|t| t.terminal_id == terminal_id)
        {
            let (recorded, close_pal) = term.emu.track_user_input(&text);
            recorded_lines = recorded;
            if close_pal || !eff.command_completion {
                term.palette = None;
            } else {
                trigger_palette = Some((tab_session_id, terminal_id.clone()));
            }
        }
    }
    for line in recorded_lines {
        st.backend.recent_commands.record(&line);
    }
    if let Some((tab_session_id, tid)) = trigger_palette {
        ensure_server_commands(st, &tab_session_id, &tid);
        recompute_active_palette(st);
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_terminal_viewport(&app, st);
    }
}

fn ensure_server_commands(st: &mut UiState, session_id: &str, terminal_id: &str) {
    let needs_fetch = st
        .tabs
        .iter()
        .find(|t| t.session_id == session_id)
        .and_then(|t| t.terminals.iter().find(|x| x.terminal_id == terminal_id))
        .is_some_and(|term| term.server_commands.is_none() && !term.server_commands_loading);
    if !needs_fetch {
        return;
    }
    if let Some(tab) = st.tab_by_session_mut(session_id) {
        if let Some(term) = tab
            .terminals
            .iter_mut()
            .find(|t| t.terminal_id == terminal_id)
        {
            term.server_commands_loading = true;
        }
    }

    let backend = st.backend.clone();
    let tx = st.ui_tx.clone();
    let sid = session_id.to_string();
    let tid = terminal_id.to_string();
    st.rt.spawn(async move {
        let probe = if cfg!(windows) {
            // Works seamlessly on Linux/macOS remote hosts or local Git Bash / WSL;
            // on native PowerShell / cmd local host, fall back silently if bash missing.
            "bash -lc 'compgen -c' 2>/dev/null; IFS=:; for d in $PATH /opt/homebrew/bin /opt/homebrew/sbin /usr/local/bin /usr/bin /bin /usr/sbin /sbin; do [ -d \"$d\" ] && ls -1 \"$d\" 2>/dev/null; done"
        } else {
            "bash -lc 'compgen -c' 2>/dev/null; IFS=:; for d in $PATH /opt/homebrew/bin /opt/homebrew/sbin /usr/local/bin /usr/bin /bin /usr/sbin /sbin; do [ -d \"$d\" ] && ls -1 \"$d\" 2>/dev/null; done"
        };
        let commands = match backend.ai_exec(&sid, probe, None).await {
            Ok(res) => parse_command_list(&res.stdout),
            Err(_) => Vec::new(),
        };
        let _ = tx.send(UiMsg::ServerCommandsLoaded {
            session_id: sid,
            terminal_id: tid,
            commands,
        });
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn recompute_active_palette(st: &mut UiState) {
    let app_theme = st.app_theme();
    let term_settings = st.settings.terminal.clone();
    let custom = st.custom_commands.clone();
    let recent = st.backend.recent_commands.snapshot();

    let Some(tab_id) = st.active_tab_id.clone() else {
        return;
    };
    let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tab_id) else {
        return;
    };
    let eff = effective_terminal_config(&term_settings, tab.is_local, app_theme);
    let profile_id = tab.profile_id.clone();
    let active_tid = tab.active_terminal_id.clone();
    let Some(term) = tab
        .terminals
        .iter_mut()
        .find(|t| t.terminal_id == active_tid)
    else {
        return;
    };

    if !eff.command_completion
        || term.emu.suspend_tracking
        || !term.emu.is_shell_prompt()
    {
        term.palette = None;
        return;
    }

    let line = term.emu.line_buffer.clone();
    if !line.is_empty() && line == term.emu.dismissed_prefix {
        term.palette = None;
        return;
    }
    let Some(ctx) = extract_command_context(&line) else {
        term.palette = None;
        return;
    };

    let builtins = match &term.server_commands {
        Some(remote) => merge_commands(&seed_commands(), remote),
        None => seed_commands(),
    };
    let items = filter_command_suggestions(
        &builtins,
        &custom,
        &recent,
        &ctx.prefix,
        profile_id.as_deref(),
        30,
    );
    if items.is_empty() {
        term.palette = None;
        return;
    }
    term.palette = Some(PaletteState {
        prefix: ctx.prefix,
        leading: ctx.leading,
        items,
        index: 0,
        user_selected: false,
    });
}

fn accept_palette_item(st: &mut UiState, idx: Option<usize>) {
    let Some(tab_id) = st.active_tab_id.clone() else {
        return;
    };
    let Some((session_id, terminal_id, payload, leading, command, cursor_abs_row)) = ({
        let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tab_id) else {
            return;
        };
        let active_tid = tab.active_terminal_id.clone();
        let Some(term) = tab
            .terminals
            .iter_mut()
            .find(|t| t.terminal_id == active_tid)
        else {
            return;
        };
        let Some(pal) = term.palette.take() else {
            return;
        };
        let chosen_idx = idx.unwrap_or(pal.index).min(pal.items.len().saturating_sub(1));
        let Some(item) = pal.items.get(chosen_idx) else {
            return;
        };
        let payload = if item.replace {
            let bs = "\x7f".repeat(pal.prefix.chars().count());
            format!("{bs}{}", item.command)
        } else {
            item.command[pal.prefix.len()..].to_string()
        };
        let cursor_abs = term.emu.live_cursor_abs_pos().abs_row;
        Some((
            tab.session_id.clone(),
            terminal_id_or(active_tid),
            payload,
            pal.leading,
            item.command.clone(),
            cursor_abs,
        ))
    }) else {
        return;
    };

    if let Some(tab) = st.tabs.iter_mut().find(|t| t.tab_id == tab_id) {
        if let Some(term) = tab
            .terminals
            .iter_mut()
            .find(|t| t.terminal_id == terminal_id)
        {
            term.emu.apply_completion(&leading, &command, cursor_abs_row);
        }
    }

    let backend = st.backend.clone();
    let bytes = payload.into_bytes();
    st.rt.spawn(async move {
        let _ = backend.ssh_write(&session_id, &terminal_id, bytes).await;
    });
    if let Some(app) = st.weak.upgrade() {
        render::sync_terminal_viewport(&app, st);
    }
}

fn terminal_id_or(s: String) -> String {
    s
}

pub fn copy_to_clipboard(text: &str) {
    if text.is_empty() {
        return;
    }
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(text.to_string());
    }
}

pub fn send_text_to_ai(st: &mut UiState, text: &str, host_label: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(app) = st.weak.upgrade() {
        let current = app.get_ai_input_text().to_string();
        let fence = format!("[{host_label}]\n```\n{trimmed}\n```");
        let next = if current.trim().is_empty() {
            format!("{fence}\n")
        } else {
            format!("{}\n\n{fence}\n", current.trim_end())
        };
        app.set_ai_collapsed(false);
        app.set_ai_input_text(next.into());
    }
}

pub fn bind(app: &AppWindow, state: &Rc<RefCell<UiState>>) {
    // Select terminal sub-tab
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_select_terminal_tab(move |tid| {
            let mut s = st.borrow_mut();
            let tid = tid.to_string();
            if let Some(tab) = s.active_tab_mut() {
                if tab.terminals.iter().any(|t| t.terminal_id == tid) {
                    tab.active_terminal_id = tid;
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_tabs(&app, &s);
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }

    // New terminal sub-tab
    {
        let st = state.clone();
        app.on_new_terminal_tab(move || {
            let s = st.borrow_mut();
            let (cols, rows) = (s.term_cols as u32, s.term_rows as u32);
            let Some(tab) = s.active_tab() else {
                return;
            };
            let tab_id = tab.tab_id.clone();
            let session_id = tab.session_id.clone();

            let (sink, rx) = EventSink::channel();
            let backend = s.backend.clone();
            let tx = s.ui_tx.clone();
            let rt = s.rt.clone();
            let rx_holder = std::sync::Arc::new(std::sync::Mutex::new(Some(rx)));
            let s_cols = cols as u16;
            let s_rows = rows as u16;

            rt.spawn(async move {
                match backend.ssh_open_terminal(&session_id, cols, rows, sink).await {
                    Ok(terminal_id) => {
                        let _ = tx.send(UiMsg::TerminalOpened {
                            tab_id,
                            session_id,
                            terminal_id,
                            cols: s_cols,
                            rows: s_rows,
                            rx: rx_holder,
                        });
                        let _ = slint::invoke_from_event_loop(|| {});
                    }
                    Err(err) => {
                        let _ = tx.send(UiMsg::ShowToast {
                            message: err.to_string(),
                            is_error: true,
                        });
                        let _ = slint::invoke_from_event_loop(|| {});
                    }
                }
            });
        });
    }

    // Close terminal sub-tab
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_close_terminal_tab(move |tid| {
            let mut s = st.borrow_mut();
            let tid = tid.to_string();
            let Some(tab) = s.active_tab_mut() else {
                return;
            };
            if tab.terminals.len() <= 1 {
                return;
            }
            let session_id = tab.session_id.clone();
            if let Some(idx) = tab.terminals.iter().position(|t| t.terminal_id == tid) {
                tab.terminals.remove(idx);
                if tab.active_terminal_id == tid {
                    tab.active_terminal_id = tab
                        .terminals
                        .get(idx.min(tab.terminals.len() - 1))
                        .map(|t| t.terminal_id.clone())
                        .unwrap_or_default();
                }
            }
            let backend = s.backend.clone();
            s.rt.spawn(async move {
                let _ = backend.ssh_close_terminal(&session_id, &tid).await;
            });
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_tabs(&app, &s);
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }

    // Rename terminal sub-tab
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_rename_terminal_tab(move |tid, title| {
            let mut s = st.borrow_mut();
            let tid = tid.to_string();
            let cleaned = title.trim().to_string();
            if let Some(tab) = s.active_tab_mut() {
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    term.title = if cleaned.is_empty() {
                        None
                    } else {
                        Some(cleaned)
                    };
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_tabs(&app, &s);
            }
        });
    }

    // Font size +/- from terminal dock bar
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_change_terminal_font_size(move |delta| {
            let mut s = st.borrow_mut();
            let next_size = (s.settings.terminal.font_size as i32 + delta).clamp(11, 22) as u8;
            if next_size == s.settings.terminal.font_size {
                return;
            }
            let mut next_term = s.settings.terminal.clone();
            next_term.font_size = next_size;
            if let Ok(saved) = s.backend.set_terminal_settings(next_term) {
                s.settings = saved;
            }
            if let Some(app) = weak.upgrade() {
                render::sync_theme_and_terminal_appearance(&app, &s);
                render::sync_terminal_viewport(&app, &mut s);
                render::sync_settings_preview(&app, &s);
            }
        });
    }

    // Clear terminal
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_clear_terminal(move || {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                let tid = tab.active_terminal_id.clone();
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    term.emu.clear_screen();
                    term.palette = None;
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }

    // Viewport resized -> update VT100 immediately + debounce SSH resize 60ms
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_viewport_resized(move |cols, rows| {
            let cols = cols.max(10) as u16;
            let rows = rows.max(4) as u16;
            let mut s = st.borrow_mut();
            s.term_cols = cols;
            s.term_rows = rows;
            let Some(tab) = s.active_tab_mut() else {
                return;
            };
            let session_id = tab.session_id.clone();
            let tid = tab.active_terminal_id.clone();
            let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) else {
                return;
            };
            if !term.emu.resize(cols, rows) {
                return;
            }
            term.palette = None;
            term.resize_nonce += 1;
            let nonce = term.resize_nonce;
            let tx = s.ui_tx.clone();
            let tid2 = tid.clone();
            let sid2 = session_id.clone();
            s.rt.spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                let _ = tx.send(UiMsg::ResizePtyIfCurrent {
                    session_id: sid2,
                    terminal_id: tid2,
                    cols,
                    rows,
                    nonce,
                });
                let _ = slint::invoke_from_event_loop(|| {});
            });
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }

    // Keyboard input
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_key_input(move |text, ctrl, alt, shift| {
            let mut s = st.borrow_mut();
            let Some(tab) = s.active_tab_mut() else {
                return;
            };
            if tab.status == "disconnected" {
                return;
            }
            let session_id = tab.session_id.clone();
            let tid = tab.active_terminal_id.clone();
            let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) else {
                return;
            };
            if term.status == "disconnected" {
                return;
            }
            // ArrowLeft/Right/Home/End/Delete dismiss completion tracking
            let ch = text.chars().next();
            if matches!(
                ch,
                Some('\u{F702}' | '\u{F703}' | '\u{F729}' | '\u{F72B}' | '\u{007f}')
            ) {
                term.emu.suspend_completion_for_navigation();
                term.palette = None;
            }
            // Jump to bottom on keypress when scrolled back
            if term.emu.scroll_offset() > 0 {
                term.emu.scroll_to_bottom();
            }

            let app_cursor = term.emu.application_cursor();
            let Some(bytes) = encode_key_bytes(text.as_str(), ctrl, alt, shift, app_cursor) else {
                return;
            };
            let _ = weak;
            send_input_bytes(&mut s, session_id, tid, bytes);
        });
    }

    // Paste clipboard into active terminal
    {
        let st = state.clone();
        app.on_terminal_paste(move || {
            let Ok(mut cb) = arboard::Clipboard::new() else {
                return;
            };
            let Ok(clip) = cb.get_text() else {
                return;
            };
            if clip.is_empty() {
                return;
            }
            let mut s = st.borrow_mut();
            let Some(tab) = s.active_tab() else {
                return;
            };
            if tab.status == "disconnected" {
                return;
            }
            let session_id = tab.session_id.clone();
            let tid = tab.active_terminal_id.clone();
            let Some(term) = tab.terminals.iter().find(|t| t.terminal_id == tid) else {
                return;
            };
            let bytes = encode_bracketed_paste(&clip, term.emu.bracketed_paste());
            send_input_bytes(&mut s, session_id, tid, bytes);
        });
    }

    // Copy selection
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_copy_selection(move || {
            let mut s = st.borrow_mut();
            let selected = {
                let Some(tab) = s.active_tab_mut() else {
                    return;
                };
                let tid = tab.active_terminal_id.clone();
                let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) else {
                    return;
                };
                term.emu.selected_text()
            };
            if selected.is_empty() {
                return;
            }
            copy_to_clipboard(&selected);
            s.copied_recently = true;
            s.clipboard_toast_nonce += 1;
            let nonce = s.clipboard_toast_nonce;
            let tx = s.ui_tx.clone();
            s.rt.spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(1400)).await;
                let _ = tx.send(UiMsg::ClearCopiedRecently { nonce });
                let _ = slint::invoke_from_event_loop(|| {});
            });
            if let Some(app) = weak.upgrade() {
                app.set_copied_recently(true);
            }
        });
    }

    // Send selection to AI
    {
        let st = state.clone();
        app.on_terminal_send_selection_to_ai(move || {
            let mut s = st.borrow_mut();
            let Some((selected, host_label)) = ({
                let Some(tab) = s.active_tab_mut() else {
                    return;
                };
                let title = tab.title.clone();
                let tid = tab.active_terminal_id.clone();
                let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) else {
                    return;
                };
                let txt = term.emu.selected_text();
                term.emu.clear_selection();
                Some((txt, title))
            }) else {
                return;
            };
            send_text_to_ai(&mut s, &selected, &host_label);
            if let Some(app) = s.weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }

    // Copy / Send Block to AI
    {
        let st = state.clone();
        app.on_terminal_copy_block(move |block_id| {
            let mut s = st.borrow_mut();
            let text = s.active_tab_mut().and_then(|tab| {
                let tid = tab.active_terminal_id.clone();
                tab.terminals
                    .iter_mut()
                    .find(|t| t.terminal_id == tid)
                    .and_then(|term| term.emu.extract_block_text(block_id as u64))
            });
            if let Some(t) = text {
                copy_to_clipboard(&t);
                let msg = crate::i18n::tr(s.locale(), crate::i18n::Msg::TerminalCopied).to_string();
                s.show_toast(msg, false);
            }
        });
    }
    {
        let st = state.clone();
        app.on_terminal_send_block_to_ai(move |block_id| {
            let mut s = st.borrow_mut();
            let info = s.active_tab_mut().and_then(|tab| {
                let label = tab.title.clone();
                let tid = tab.active_terminal_id.clone();
                let txt = tab
                    .terminals
                    .iter_mut()
                    .find(|t| t.terminal_id == tid)
                    .and_then(|term| term.emu.extract_block_text(block_id as u64))?;
                Some((txt, label))
            });
            if let Some((txt, label)) = info {
                send_text_to_ai(&mut s, &txt, &label);
            }
        });
    }

    // Wheel scrolling & jump to bottom
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_scroll_wheel(move |lines| {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                let tid = tab.active_terminal_id.clone();
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    term.emu.scroll_by_delta(lines as isize);
                    term.palette = None;
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_scroll_to_bottom(move || {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                let tid = tab.active_terminal_id.clone();
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    term.emu.scroll_to_bottom();
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }

    // Mouse selection
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_selection_start(move |row, col| {
            let mut s = st.borrow_mut();
            s.copied_recently = false;
            if let Some(tab) = s.active_tab_mut() {
                let tid = tab.active_terminal_id.clone();
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    let pos = term.emu.select_visible_cell(row.max(0) as u16, col.max(0) as u16);
                    term.emu.selection_anchor = Some(pos);
                    term.emu.selection_focus = Some(pos);
                    term.palette = None;
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_selection_update(move |row, col| {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                let tid = tab.active_terminal_id.clone();
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    let pos = term.emu.select_visible_cell(row.max(0) as u16, col.max(0) as u16);
                    term.emu.selection_focus = Some(pos);
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_selection_end(move || {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                let tid = tab.active_terminal_id.clone();
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    if term.emu.normalized_selection().is_none() {
                        term.emu.clear_selection();
                    }
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }

    // Command completion palette actions
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_palette_move(move |delta| {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                let tid = tab.active_terminal_id.clone();
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    if let Some(pal) = &mut term.palette {
                        if !pal.items.is_empty() {
                            let len = pal.items.len() as i32;
                            pal.index = ((pal.index as i32 + delta).rem_euclid(len)) as usize;
                            pal.user_selected = true;
                        }
                    }
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }
    {
        let st = state.clone();
        app.on_terminal_palette_accept(move |idx| {
            let mut s = st.borrow_mut();
            let chosen = if idx < 0 { None } else { Some(idx as usize) };
            accept_palette_item(&mut s, chosen);
        });
    }
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_terminal_palette_dismiss(move || {
            let mut s = st.borrow_mut();
            if let Some(tab) = s.active_tab_mut() {
                let tid = tab.active_terminal_id.clone();
                if let Some(term) = tab.terminals.iter_mut().find(|t| t.terminal_id == tid) {
                    term.emu.dismissed_prefix = term.emu.line_buffer.clone();
                    term.palette = None;
                }
            }
            if let Some(app) = weak.upgrade() {
                render::sync_terminal_viewport(&app, &mut s);
            }
        });
    }
}
