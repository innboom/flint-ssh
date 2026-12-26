use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::ai_presets::{
    build_wire, chat_title_from, is_read_only_command, parse_run_command, AiChatMessage,
    AiTerminalEntry, AiToolCallState, AiToolStatus, ChatRole,
};
use crate::error::AppError;
use crate::events::EventSink;
use crate::i18n::{translate_error, tr, Msg};
use crate::models::{
    AiChatRequest, AiContext, AiEvent, AiServerRef, AiToolCall, ChatSession, ExecOutputEvent,
    ExecResult,
};
use crate::ui::render;
use crate::ui::state::{AiPhase, AppWindow, ToolDecision, UiMsg, UiState};
use crate::ui::terminal_ctrl::copy_to_clipboard;

fn build_ai_context(st: &UiState) -> Option<AiContext> {
    let project_id = st.active_project_id.as_deref()?;
    let project = st.projects.iter().find(|p| p.id == project_id)?;
    let servers: Vec<AiServerRef> = project
        .server_ids
        .iter()
        .filter_map(|sid| st.profiles.iter().find(|p| &p.id == sid))
        .map(|p| AiServerRef {
            name: render::display_profile_name(p, st.locale()),
            host: p.host.clone(),
            username: p.username.clone(),
        })
        .collect();
    let active = st.active_tab();
    Some(AiContext {
        project: Some(project.name.clone()),
        servers,
        active_server: active.map(|t| t.title.clone()),
        host: active.map(|t| t.host.clone()).unwrap_or_default(),
        username: active.map(|t| t.username.clone()).unwrap_or_default(),
        home_dir: active.map(|t| t.home_dir.clone()).unwrap_or_default(),
        current_path: active.map(|t| t.current_path.clone()).unwrap_or_default(),
        ai_username: active.and_then(|t| t.ai_account.clone()),
        ai_shared: active.is_none_or(|t| t.ai_shared),
    })
}

fn match_server_session<'a>(hint: &str, tabs: &'a [&crate::ui::state::SessionTabState]) -> Option<&'a crate::ui::state::SessionTabState> {
    let query = hint.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    if let Some(exact) = tabs.iter().find(|t| {
        t.title.to_lowercase() == query
            || t.host.to_lowercase() == query
            || format!("{}@{}", t.username, t.host).to_lowercase() == query
    }) {
        return Some(exact);
    }
    tabs.iter()
        .find(|t| t.title.to_lowercase().contains(&query) || t.host.to_lowercase().contains(&query))
        .copied()
}

pub fn persist_active_chat(st: &mut UiState) {
    let (Some(project_id), Some(chat_id)) =
        (st.active_project_id.clone(), st.active_chat_id.clone())
    else {
        return;
    };
    let msgs = st
        .messages_by_chat
        .get(&chat_id)
        .cloned()
        .unwrap_or_default();
    if msgs.is_empty() {
        return;
    }
    let fallback = tr(st.locale(), Msg::AiNewChat).to_string();
    let title = chat_title_from(&msgs, &fallback);
    let raw_msgs: Vec<serde_json::Value> = msgs
        .into_iter()
        .filter_map(|mut m| {
            m.streaming = false;
            serde_json::to_value(m).ok()
        })
        .collect();
    let session = ChatSession {
        id: chat_id.clone(),
        project_id: project_id.clone(),
        title,
        messages: raw_msgs,
        created_at: String::new(),
        updated_at: String::new(),
    };
    if let Ok(summary) = st.backend.save_chat_session(session) {
        let entry = st.chats_by_project.entry(project_id).or_default();
        if let Some(pos) = entry.iter().position(|c| c.id == summary.id) {
            entry[pos] = summary;
        } else {
            entry.insert(0, summary);
        }
        if let Some(app) = st.weak.upgrade() {
            render::sync_sidebar(&app, st);
        }
    }
}

fn upsert_ai_terminal_entry(st: &mut UiState, project_id: &str, entry: AiTerminalEntry) {
    let list = st
        .ai_terminal_entries_by_project
        .entry(project_id.to_string())
        .or_default();
    if let Some(pos) = list.iter().position(|e| e.id == entry.id) {
        list[pos] = entry;
    } else {
        list.push(entry);
        if list.len() > 100 {
            let drain_n = list.len() - 100;
            list.drain(0..drain_n);
        }
    }
}

fn start_next_turn(st: &mut UiState, run_id: u64, wire: Vec<serde_json::Value>) {
    if st.ai_run_id != run_id || st.ai_abort {
        st.ai_phase = AiPhase::Idle;
        persist_active_chat(st);
        if let Some(app) = st.weak.upgrade() {
            render::sync_ai_panel(&app, st);
        }
        return;
    }
    let Some(chat_id) = st.active_chat_id.clone() else {
        st.ai_phase = AiPhase::Idle;
        return;
    };
    let assistant_id = Uuid::new_v4().to_string();
    st.messages_by_chat
        .entry(chat_id)
        .or_default()
        .push(AiChatMessage {
            id: assistant_id.clone(),
            role: ChatRole::Assistant,
            content: String::new(),
            tool_calls: Vec::new(),
            streaming: true,
            error: None,
            stopped: false,
        });
    st.ai_phase = AiPhase::Streaming;
    let request_id = Uuid::new_v4().to_string();
    st.ai_active_request_id = Some(request_id.clone());

    if let Some(app) = st.weak.upgrade() {
        render::sync_ai_panel(&app, st);
    }

    let context = build_ai_context(st);
    let backend = st.backend.clone();
    let tx = st.ui_tx.clone();
    let (sink, mut rx) = EventSink::channel();
    let wire_for_next = wire.clone();

    let tx_delta = tx.clone();
    let msg_id_delta = assistant_id.clone();
    st.rt.spawn(async move {
        while let Some(ev) = rx.recv().await {
            let _ = tx_delta.send(UiMsg::AiEvent {
                run_id,
                msg_id: msg_id_delta.clone(),
                event: ev,
            });
            let _ = slint::invoke_from_event_loop(|| {});
        }
    });

    st.rt.spawn(async move {
        let req = AiChatRequest {
            request_id,
            messages: wire,
            context,
        };
        let res = backend.ai_chat(req, sink).await;
        let msg = match res {
            Ok(ok) => UiMsg::AiTurnResult {
                run_id,
                assistant_id,
                wire: wire_for_next,
                content: ok.content,
                tool_calls: ok.tool_calls,
                error: None,
            },
            Err(err) => UiMsg::AiTurnResult {
                run_id,
                assistant_id,
                wire: wire_for_next,
                content: String::new(),
                tool_calls: Vec::new(),
                error: Some(err),
            },
        };
        let _ = tx.send(msg);
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn on_ai_event(st: &mut UiState, run_id: u64, msg_id: &str, event: AiEvent) {
    if st.ai_run_id != run_id {
        return;
    }
    let Some(chat_id) = st.active_chat_id.as_deref() else {
        return;
    };
    if let Some(msgs) = st.messages_by_chat.get_mut(chat_id) {
        if let Some(msg) = msgs.iter_mut().find(|m| m.id == msg_id) {
            match event {
                AiEvent::Delta { text } => msg.content.push_str(&text),
            }
        }
    }
    if let Some(app) = st.weak.upgrade() {
        render::sync_ai_panel(&app, st);
    }
}

pub fn on_ai_turn_result(
    st: &mut UiState,
    run_id: u64,
    assistant_id: String,
    _wire: Vec<serde_json::Value>,
    content: String,
    tool_calls: Vec<AiToolCall>,
    error: Option<AppError>,
) {
    if st.ai_run_id != run_id {
        return;
    }
    st.ai_active_request_id = None;
    let locale = st.locale();
    let active_pid = st.active_project_id.clone();

    if let Some(err) = error {
        let is_cancelled = matches!(err, AppError::AiCancelled);
        let err_text = if is_cancelled {
            String::new()
        } else {
            translate_error(locale, &err)
        };
        if let Some(cid) = st.active_chat_id.clone() {
            if let Some(msgs) = st.messages_by_chat.get_mut(&cid) {
                if let Some(m) = msgs.iter_mut().find(|m| m.id == assistant_id) {
                    m.streaming = false;
                    m.stopped = is_cancelled || st.ai_abort;
                    if !err_text.is_empty() {
                        m.error = Some(err_text);
                    }
                }
            }
        }
        st.ai_phase = AiPhase::Idle;
        persist_active_chat(st);
        if let Some(app) = st.weak.upgrade() {
            render::sync_ai_panel(&app, st);
        }
        return;
    }

    // Collect candidate project servers for target resolution
    let project_tabs: Vec<&crate::ui::state::SessionTabState> = st
        .tabs
        .iter()
        .filter(|t| {
            active_pid.is_none()
                || t.project_id.is_none()
                || t.project_id.as_deref() == active_pid.as_deref()
        })
        .collect();
    let default_tab = st.active_tab();

    let call_states: Vec<AiToolCallState> = tool_calls
        .into_iter()
        .map(|call| {
            let parsed = if call.name == "run_command" {
                parse_run_command(&call.arguments)
            } else {
                None
            };
            let matched = parsed
                .as_ref()
                .and_then(|p| p.server.as_deref())
                .and_then(|hint| match_server_session(hint, &project_tabs))
                .or(default_tab);
            AiToolCallState {
                id: call.id,
                name: call.name,
                arguments: call.arguments,
                command: parsed
                    .as_ref()
                    .map(|p| p.command.clone())
                    .unwrap_or_default(),
                purpose: parsed.map(|p| p.purpose).unwrap_or_default(),
                status: AiToolStatus::Pending,
                auto_approved: None,
                session_id: matched.map(|t| t.session_id.clone()),
                workspace_name: matched.map(|t| t.title.clone()).unwrap_or_default(),
                result: None,
                error: None,
            }
        })
        .collect();

    if let Some(cid) = st.active_chat_id.clone() {
        if let Some(msgs) = st.messages_by_chat.get_mut(&cid) {
            if let Some(m) = msgs.iter_mut().find(|m| m.id == assistant_id) {
                m.streaming = false;
                if !content.is_empty() {
                    m.content = content;
                }
                m.tool_calls = call_states;
            }
        }
    }

    if st.ai_abort {
        st.ai_phase = AiPhase::Idle;
        persist_active_chat(st);
        if let Some(app) = st.weak.upgrade() {
            render::sync_ai_panel(&app, st);
        }
        return;
    }

    process_next_pending_tool(st, run_id, assistant_id);
}

fn process_next_pending_tool(st: &mut UiState, run_id: u64, assistant_id: String) {
    if st.ai_run_id != run_id || st.ai_abort {
        st.ai_phase = AiPhase::Idle;
        persist_active_chat(st);
        if let Some(app) = st.weak.upgrade() {
            render::sync_ai_panel(&app, st);
        }
        return;
    }

    let Some(chat_id) = st.active_chat_id.clone() else {
        st.ai_phase = AiPhase::Idle;
        return;
    };

    // Find next Pending tool call in assistant message
    let next_call = st
        .messages_by_chat
        .get(&chat_id)
        .and_then(|msgs| msgs.iter().find(|m| m.id == assistant_id))
        .and_then(|m| {
            m.tool_calls
                .iter()
                .find(|c| c.status == AiToolStatus::Pending)
                .cloned()
        });

    let Some(call) = next_call else {
        // All tool calls in this assistant turn resolved!
        let has_any_calls = st
            .messages_by_chat
            .get(&chat_id)
            .and_then(|msgs| msgs.iter().find(|m| m.id == assistant_id))
            .is_some_and(|m| !m.tool_calls.is_empty());

        if has_any_calls {
            let wire = st
                .messages_by_chat
                .get(&chat_id)
                .map(|msgs| build_wire(msgs))
                .unwrap_or_default();
            start_next_turn(st, run_id, wire);
        } else {
            st.ai_phase = AiPhase::Idle;
            persist_active_chat(st);
            if let Some(app) = st.weak.upgrade() {
                render::sync_ai_panel(&app, st);
            }
        }
        return;
    };

    // Malformed tool call -> mark rejected and advance
    if call.command.is_empty() {
        update_tool_call(st, &assistant_id, &call.id, |c| {
            c.status = AiToolStatus::Rejected;
            c.error = Some("Unsupported or malformed tool call".to_string());
        });
        process_next_pending_tool(st, run_id, assistant_id);
        return;
    }

    let perm = st.settings.ai_permission.as_str();
    let auto_run = perm == "auto" || (perm == "smart" && is_read_only_command(&call.command));
    if auto_run {
        execute_tool_call(st, run_id, assistant_id, call, true);
        return;
    }

    // Wait for explicit user approval via Run / Reject buttons
    st.ai_phase = AiPhase::Approving;
    st.ai_pending_call_id = Some(call.id.clone());
    let (d_tx, _d_rx) = oneshot::channel::<ToolDecision>();
    st.ai_pending_decision = Some(d_tx);

    if let Some(app) = st.weak.upgrade() {
        render::sync_ai_panel(&app, st);
    }
}

fn update_tool_call(
    st: &mut UiState,
    msg_id: &str,
    call_id: &str,
    f: impl FnOnce(&mut AiToolCallState),
) {
    if let Some(cid) = st.active_chat_id.clone() {
        if let Some(msgs) = st.messages_by_chat.get_mut(&cid) {
            if let Some(msg) = msgs.iter_mut().find(|m| m.id == msg_id) {
                if let Some(call) = msg.tool_calls.iter_mut().find(|c| c.id == call_id) {
                    f(call);
                }
            }
        }
    }
}

fn execute_tool_call(
    st: &mut UiState,
    run_id: u64,
    assistant_id: String,
    mut call: AiToolCallState,
    auto_approved: bool,
) {
    let locale = st.locale();
    let active_pid = st.active_project_id.clone().unwrap_or_default();
    let session_id = call
        .session_id
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| st.active_tab().map(|t| t.session_id.clone()));

    let Some(session_id) = session_id else {
        let err_msg = tr(locale, Msg::AiToolNeedTarget).to_string();
        update_tool_call(st, &assistant_id, &call.id, |c| {
            c.status = AiToolStatus::Failed;
            c.error = Some(err_msg);
        });
        process_next_pending_tool(st, run_id, assistant_id);
        return;
    };

    let target_name = if !call.workspace_name.is_empty() {
        call.workspace_name.clone()
    } else {
        st.tabs
            .iter()
            .find(|t| t.session_id == session_id)
            .map(|t| t.title.clone())
            .unwrap_or_default()
    };

    call.session_id = Some(session_id.clone());
    call.workspace_name = target_name.clone();
    call.status = AiToolStatus::Running;
    call.auto_approved = if auto_approved { Some(true) } else { None };

    update_tool_call(st, &assistant_id, &call.id, |c| {
        c.status = AiToolStatus::Running;
        c.auto_approved = if auto_approved { Some(true) } else { None };
        c.session_id = Some(session_id.clone());
        c.workspace_name = target_name.clone();
    });

    if !active_pid.is_empty() {
        upsert_ai_terminal_entry(
            st,
            &active_pid,
            AiTerminalEntry {
                id: call.id.clone(),
                session_id: session_id.clone(),
                server_name: if target_name.is_empty() {
                    None
                } else {
                    Some(target_name.clone())
                },
                command: call.command.clone(),
                purpose: call.purpose.clone(),
                status: AiToolStatus::Running,
                auto_approved,
                stdout: String::new(),
                stderr: String::new(),
                exit_code: None,
                timed_out: false,
                truncated: false,
                error: None,
            },
        );
    }

    st.ai_phase = AiPhase::Executing;
    if let Some(app) = st.weak.upgrade() {
        render::sync_ai_panel(&app, st);
    }

    let (sink, mut rx) = EventSink::channel();
    let tx_out = st.ui_tx.clone();
    let call_id_out = call.id.clone();
    st.rt.spawn(async move {
        while let Some(ev) = rx.recv().await {
            let _ = tx_out.send(UiMsg::AiToolOutput {
                run_id,
                call_id: call_id_out.clone(),
                event: ev,
            });
            let _ = slint::invoke_from_event_loop(|| {});
        }
    });

    let backend = st.backend.clone();
    let tx_done = st.ui_tx.clone();
    let cmd = call.command.clone();
    st.rt.spawn(async move {
        let res = backend.ai_exec(&session_id, &cmd, Some(sink)).await;
        let _ = tx_done.send(UiMsg::AiToolDone {
            run_id,
            assistant_id,
            call,
            result: res,
        });
        let _ = slint::invoke_from_event_loop(|| {});
    });
}

pub fn on_tool_output(st: &mut UiState, run_id: u64, call_id: &str, event: ExecOutputEvent) {
    if st.ai_run_id != run_id {
        return;
    }
    let Some(pid) = st.active_project_id.clone() else {
        return;
    };
    if let Some(list) = st.ai_terminal_entries_by_project.get_mut(&pid) {
        if let Some(entry) = list.iter_mut().find(|e| e.id == call_id) {
            match event {
                ExecOutputEvent::Stdout { text } => {
                    entry.stdout.push_str(&text);
                    if entry.stdout.len() > 32768 {
                        let start = entry.stdout.len() - 32768;
                        let cut = entry.stdout.ceil_char_boundary(start);
                        entry.stdout = entry.stdout[cut..].to_string();
                    }
                }
                ExecOutputEvent::Stderr { text } => {
                    entry.stderr.push_str(&text);
                    if entry.stderr.len() > 16384 {
                        let start = entry.stderr.len() - 16384;
                        let cut = entry.stderr.ceil_char_boundary(start);
                        entry.stderr = entry.stderr[cut..].to_string();
                    }
                }
            }
            if let Some(app) = st.weak.upgrade() {
                render::sync_ai_panel(&app, st);
            }
        }
    }
}

pub fn on_tool_done(
    st: &mut UiState,
    run_id: u64,
    assistant_id: String,
    call: AiToolCallState,
    result: Result<ExecResult, AppError>,
) {
    if st.ai_run_id != run_id {
        return;
    }
    let locale = st.locale();
    let active_pid = st.active_project_id.clone().unwrap_or_default();

    match result {
        Ok(res) => {
            let status = if res.exit_code == Some(0) && !res.timed_out {
                AiToolStatus::Ok
            } else {
                AiToolStatus::Failed
            };
            update_tool_call(st, &assistant_id, &call.id, |c| {
                c.status = status;
                c.result = Some(res.clone());
            });
            if !active_pid.is_empty() {
                upsert_ai_terminal_entry(
                    st,
                    &active_pid,
                    AiTerminalEntry {
                        id: call.id.clone(),
                        session_id: call.session_id.unwrap_or_default(),
                        server_name: if call.workspace_name.is_empty() {
                            None
                        } else {
                            Some(call.workspace_name)
                        },
                        command: call.command,
                        purpose: call.purpose,
                        status,
                        auto_approved: call.auto_approved.unwrap_or(false),
                        stdout: res.stdout,
                        stderr: res.stderr,
                        exit_code: res.exit_code,
                        timed_out: res.timed_out,
                        truncated: res.truncated,
                        error: None,
                    },
                );
            }
        }
        Err(err) => {
            let err_msg = translate_error(locale, &err);
            update_tool_call(st, &assistant_id, &call.id, |c| {
                c.status = AiToolStatus::Failed;
                c.error = Some(err_msg.clone());
            });
            if !active_pid.is_empty() {
                upsert_ai_terminal_entry(
                    st,
                    &active_pid,
                    AiTerminalEntry {
                        id: call.id.clone(),
                        session_id: call.session_id.unwrap_or_default(),
                        server_name: if call.workspace_name.is_empty() {
                            None
                        } else {
                            Some(call.workspace_name)
                        },
                        command: call.command,
                        purpose: call.purpose,
                        status: AiToolStatus::Failed,
                        auto_approved: call.auto_approved.unwrap_or(false),
                        stdout: String::new(),
                        stderr: String::new(),
                        exit_code: None,
                        timed_out: false,
                        truncated: false,
                        error: Some(err_msg),
                    },
                );
            }
        }
    }

    process_next_pending_tool(st, run_id, assistant_id);
}

pub fn bind(app: &AppWindow, state: &Rc<RefCell<UiState>>) {
    // Send user message
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_send_message(move |text| {
            let mut s = st.borrow_mut();
            let content = text.trim().to_string();
            if content.is_empty() || s.ai_phase != AiPhase::Idle {
                return;
            }
            if !render::is_ai_configured(&s) {
                s.active_modal = Some("settings".to_string());
                if let Some(app) = weak.upgrade() {
                    app.set_settings_tab(2);
                    app.set_active_modal("settings".into());
                    render::sync_ai_settings_tab(&app, &s);
                }
                return;
            }
            let Some(project_id) = s.active_project_id.clone() else {
                return;
            };
            let chat_id = s
                .active_chat_id
                .clone()
                .unwrap_or_else(|| {
                    let cid = Uuid::new_v4().to_string();
                    s.active_chat_id = Some(cid.clone());
                    let fallback = tr(s.locale(), Msg::AiNewChat).to_string();
                    let active_pid = s.active_project_id.clone().unwrap_or_default();
                    s.chats_by_project.entry(project_id).or_default().insert(
                        0,
                        crate::models::ChatSessionSummary {
                            id: cid.clone(),
                            project_id: active_pid,
                            title: fallback,
                            updated_at: String::new(),
                            message_count: 0,
                        },
                    );
                    cid
                });

            if let Some(app) = weak.upgrade() {
                app.set_ai_input_text("".into());
            }

            s.ai_abort = false;
            s.ai_run_id += 1;
            let run_id = s.ai_run_id;

            let list = s.messages_by_chat.entry(chat_id).or_default();
            list.push(AiChatMessage {
                id: Uuid::new_v4().to_string(),
                role: ChatRole::User,
                content,
                tool_calls: Vec::new(),
                streaming: false,
                error: None,
                stopped: false,
            });
            let wire = build_wire(list);
            persist_active_chat(&mut s);
            start_next_turn(&mut s, run_id, wire);
        });
    }

    // Stop streaming or waiting for approval
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_stop(move || {
            let mut s = st.borrow_mut();
            s.ai_abort = true;
            s.ai_run_id += 1;
            if let Some(req_id) = s.ai_active_request_id.take() {
                let backend = s.backend.clone();
                s.rt.spawn(async move {
                    backend.ai_cancel(&req_id).await;
                });
            }
            if let Some(tx) = s.ai_pending_decision.take() {
                let _ = tx.send(ToolDecision::Stop);
            }
            s.ai_pending_call_id = None;
            let stopped_lbl = tr(s.locale(), Msg::AiStopped).to_string();
            if let Some(cid) = s.active_chat_id.clone() {
                if let Some(msgs) = s.messages_by_chat.get_mut(&cid) {
                    for m in msgs.iter_mut() {
                        let has_open = m.tool_calls.iter().any(|c| {
                            matches!(c.status, AiToolStatus::Pending | AiToolStatus::Running)
                        });
                        if m.streaming || has_open {
                            m.streaming = false;
                            m.stopped = true;
                            for c in &mut m.tool_calls {
                                if c.status == AiToolStatus::Pending {
                                    c.status = AiToolStatus::Rejected;
                                } else if c.status == AiToolStatus::Running {
                                    c.status = AiToolStatus::Failed;
                                    c.error = Some(stopped_lbl.clone());
                                }
                            }
                        }
                    }
                }
            }
            if let Some(pid) = s.active_project_id.clone() {
                if let Some(entries) = s.ai_terminal_entries_by_project.get_mut(&pid) {
                    for e in entries.iter_mut() {
                        if e.status == AiToolStatus::Pending {
                            e.status = AiToolStatus::Rejected;
                        } else if e.status == AiToolStatus::Running {
                            e.status = AiToolStatus::Failed;
                            e.error = Some(stopped_lbl.clone());
                        }
                    }
                }
            }
            s.ai_phase = AiPhase::Idle;
            persist_active_chat(&mut s);
            if let Some(app) = weak.upgrade() {
                render::sync_ai_panel(&app, &s);
            }
        });
    }

    // Decide pending tool call (Run / Reject)
    {
        let st = state.clone();
        app.on_ai_decide_tool(move |call_id, decision| {
            let mut s = st.borrow_mut();
            let call_id = call_id.to_string();
            let decision = decision.to_string();
            if s.ai_phase != AiPhase::Approving {
                return;
            }
            let Some(cid) = s.active_chat_id.clone() else {
                return;
            };
            let run_id = s.ai_run_id;
            let found = s.messages_by_chat.get(&cid).and_then(|msgs| {
                for m in msgs.iter().rev() {
                    if let Some(call) = m.tool_calls.iter().find(|c| c.id == call_id) {
                        return Some((m.id.clone(), call.clone()));
                    }
                }
                None
            });
            let Some((msg_id, call)) = found else {
                return;
            };
            s.ai_pending_decision = None;
            s.ai_pending_call_id = None;

            if decision == "run" {
                execute_tool_call(&mut s, run_id, msg_id, call, false);
            } else {
                update_tool_call(&mut s, &msg_id, &call.id, |c| {
                    c.status = AiToolStatus::Rejected;
                });
                if let Some(pid) = s.active_project_id.clone() {
                    upsert_ai_terminal_entry(
                        &mut s,
                        &pid,
                        AiTerminalEntry {
                            id: call.id.clone(),
                            session_id: call.session_id.unwrap_or_default(),
                            server_name: if call.workspace_name.is_empty() {
                                None
                            } else {
                                Some(call.workspace_name)
                            },
                            command: call.command,
                            purpose: call.purpose,
                            status: AiToolStatus::Rejected,
                            auto_approved: false,
                            stdout: String::new(),
                            stderr: String::new(),
                            exit_code: None,
                            timed_out: false,
                            truncated: false,
                            error: None,
                        },
                    );
                }
                process_next_pending_tool(&mut s, run_id, msg_id);
            }
        });
    }

    // Change target server of pending tool call
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_set_tool_target(move |msg_id, call_id, session_id| {
            let mut s = st.borrow_mut();
            let title = s
                .tabs
                .iter()
                .find(|t| t.session_id == session_id.as_str())
                .map(|t| t.title.clone())
                .unwrap_or_default();
            let sid = session_id.to_string();
            update_tool_call(&mut s, msg_id.as_str(), call_id.as_str(), |c| {
                c.session_id = Some(sid);
                c.workspace_name = title;
            });
            if let Some(app) = weak.upgrade() {
                render::sync_ai_panel(&app, &s);
            }
        });
    }

    // Clear AI terminal drawer
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_clear_terminal(move || {
            let mut s = st.borrow_mut();
            if let Some(pid) = s.active_project_id.clone() {
                s.ai_terminal_entries_by_project.remove(&pid);
            }
            if let Some(app) = weak.upgrade() {
                render::sync_ai_panel(&app, &s);
            }
        });
    }

    // Permission level
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_set_permission(move |perm| {
            let mut s = st.borrow_mut();
            if let Ok(saved) = s.backend.set_ai_permission(perm.as_str()) {
                s.settings = saved;
            }
            if let Some(app) = weak.upgrade() {
                render::sync_ai_panel(&app, &s);
            }
        });
    }

    // Switch model directly from composer popup
    {
        let st = state.clone();
        let weak = app.as_weak();
        app.on_ai_switch_model(move |provider_id, model| {
            let mut s = st.borrow_mut();
            let base_url = s
                .ai_config
                .as_ref()
                .and_then(|c| c.providers.iter().find(|p| p.id == provider_id.as_str()))
                .map(|p| p.base_url.clone())
                .unwrap_or_else(|| {
                    crate::ai_presets::get_provider_preset(provider_id.as_str())
                        .base_url
                        .to_string()
                });
            let req = crate::models::SaveAiConfigRequest {
                provider_id: Some(provider_id.to_string()),
                base_url,
                model: model.to_string(),
                models: None,
                activate: true,
                api_key: None,
                clear_api_key: false,
            };
            match s.backend.ai_save_config(req) {
                Ok(cfg) => {
                    s.ai_config = Some(cfg);
                    if let Some(app) = weak.upgrade() {
                        render::sync_sidebar(&app, &s);
                        render::sync_ai_panel(&app, &s);
                    }
                }
                Err(err) => {
                    let msg = translate_error(s.locale(), &err);
                    s.show_toast(msg, true);
                }
            }
        });
    }

    // Copy / Link clicked
    {
        let st = state.clone();
        app.on_copy_text(move |txt| {
            copy_to_clipboard(txt.as_str());
            let mut s = st.borrow_mut();
            let msg = tr(s.locale(), Msg::TerminalCopied).to_string();
            s.show_toast(msg, false);
        });
    }
    {
        let st = state.clone();
        app.on_open_link(move |url| {
            if crate::updater::open_https_url_in_browser(url.as_str()).is_err() {
                copy_to_clipboard(url.as_str());
                let mut s = st.borrow_mut();
                let msg = tr(s.locale(), Msg::TerminalCopied).to_string();
                s.show_toast(format!("{msg}: {url}"), false);
            }
        });
    }
}
