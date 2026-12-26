use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::models::{
    AiChatRequest, AiChatResult, AiConfig, AiContext, AiEvent, AiProviderConfig, AiToolCall,
    SaveAiConfigRequest,
};
use crate::storage::{infer_provider_id, Storage};

/// Upper bound for a whole conversation turn, including streaming the answer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
const MODELS_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Error bodies are shown in the UI, so keep only a readable prefix.
const MAX_ERROR_BODY: usize = 800;

pub struct AiService {
    client: reqwest::Client,
    /// One cancellation token per in-flight request, keyed by request id.
    cancels: RwLock<HashMap<String, CancellationToken>>,
}

impl Default for AiService {
    fn default() -> Self {
        Self::new()
    }
}

impl AiService {
    pub fn new() -> Self {
        // Refuse cross-host or HTTPS->HTTP downgrade redirects so API bearer tokens
        // cannot be redirected onto cleartext links or unintended third-party hosts.
        let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("too many HTTP redirects");
            }
            if let Some(prev) = attempt.previous().last() {
                let downgrade = prev.scheme() == "https" && attempt.url().scheme() != "https";
                let cross_host = prev.host_str() != attempt.url().host_str()
                    || prev.port_or_known_default() != attempt.url().port_or_known_default();
                if downgrade || cross_host {
                    return attempt.stop();
                }
            }
            attempt.follow()
        });
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(redirect_policy)
            .user_agent(concat!("FlintSSH/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            cancels: RwLock::new(HashMap::new()),
        }
    }

    pub fn config(&self, storage: &Storage) -> Result<AiConfig, AppError> {
        let settings = storage.get_ai_settings()?;
        let legacy_id = infer_provider_id(&settings.base_url).to_string();
        let active_provider = settings
            .active_provider
            .clone()
            .unwrap_or_else(|| legacy_id.clone());

        let entries = if !settings.providers.is_empty() {
            settings.providers.clone()
        } else if storage.has_saved_ai_config() {
            vec![crate::models::AiProviderEntry {
                id: active_provider.clone(),
                base_url: settings.base_url.clone(),
                model: settings.model.clone(),
                models: Vec::new(),
            }]
        } else {
            Vec::new()
        };

        let providers: Vec<AiProviderConfig> = entries
            .into_iter()
            .map(|entry| {
                let has_api_key =
                    storage.has_ai_provider_api_key(&entry.id, entry.id == legacy_id);
                AiProviderConfig {
                    id: entry.id,
                    base_url: entry.base_url,
                    model: entry.model,
                    models: entry.models,
                    has_api_key,
                }
            })
            .collect();

        let has_api_key = providers
            .iter()
            .find(|p| p.id == active_provider)
            .map(|p| p.has_api_key)
            .unwrap_or_else(|| storage.has_ai_provider_api_key(&active_provider, active_provider == legacy_id));

        Ok(AiConfig {
            active_provider,
            base_url: settings.base_url,
            model: settings.model,
            has_api_key,
            providers,
        })
    }

    pub fn save_config(
        &self,
        storage: &Storage,
        req: SaveAiConfigRequest,
    ) -> Result<AiConfig, AppError> {
        let settings = storage.get_ai_settings()?;
        let legacy_id = infer_provider_id(&settings.base_url);
        let provider_id = req
            .provider_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| infer_provider_id(&req.base_url))
            .to_string();

        storage.upsert_ai_provider(
            &provider_id,
            &req.base_url,
            &req.model,
            req.models.clone(),
            req.activate,
        )?;

        if req.clear_api_key {
            storage.clear_ai_provider_api_key(&provider_id, provider_id == legacy_id)?;
        } else if let Some(api_key) = req.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty())
        {
            if api_key.len() > 8192 {
                return Err(AppError::InvalidInput("API key is too long".to_string()));
            }
            storage.set_ai_provider_api_key(&provider_id, api_key)?;
        }
        self.config(storage)
    }

    pub async fn list_models(
        &self,
        storage: Arc<Storage>,
        provider_id: Option<String>,
    ) -> Result<Vec<String>, AppError> {
        let settings = storage.get_ai_settings()?;
        let legacy_id = infer_provider_id(&settings.base_url).to_string();
        let active_id = settings
            .active_provider
            .clone()
            .unwrap_or_else(|| legacy_id.clone());
        let target_id = provider_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| active_id.clone());

        let base_url = settings
            .providers
            .iter()
            .find(|p| p.id == target_id)
            .map(|p| p.base_url.clone())
            .unwrap_or_else(|| settings.base_url.clone());

        let api_key =
            load_provider_api_key(storage.clone(), target_id.clone(), target_id == legacy_id)
                .await?;
        if api_key.is_none() && !is_local_endpoint(&base_url) {
            return Err(AppError::Ai(
                "请先在 AI 设置中填写 API Key".to_string(),
            ));
        }
        let url = join_endpoint(&base_url, "models");

        let request = self.client.get(url).timeout(MODELS_TIMEOUT);
        let response = with_optional_key(request, api_key.as_deref())
            .send()
            .await
            .map_err(|err| AppError::Ai(format!("无法连接模型服务: {err}")))?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AppError::Ai(format!(
                "服务端返回 {status}: {}",
                extract_error_message(&body)
            )));
        }

        let value: Value = serde_json::from_str(&body)
            .map_err(|err| AppError::Ai(format!("模型列表不是合法 JSON: {err}")))?;
        let mut ids: Vec<String> = value
            .get("data")
            .or_else(|| value.get("models"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        item.get("id")
                            .or_else(|| item.get("name"))
                            .or_else(|| item.get("model"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();

        ids.sort();
        ids.dedup();
        if ids.is_empty() {
            return Err(AppError::Ai(
                "服务端未返回任何模型，请检查 API 地址是否兼容 OpenAI 接口".to_string(),
            ));
        }
        let _ = storage.save_ai_provider_models(&target_id, ids.clone());
        Ok(ids)
    }

    /// Streams one assistant turn. Deltas are reported through `emit`; the final
    /// message is returned, so a fast invoke response can never race the events.
    pub async fn chat(
        &self,
        storage: Arc<Storage>,
        req: AiChatRequest,
        emit: &(dyn Fn(AiEvent) + Send + Sync),
    ) -> Result<AiChatResult, AppError> {
        let token = CancellationToken::new();
        {
            let mut cancels = self.cancels.write().await;
            if let Some(previous) = cancels.insert(req.request_id.clone(), token.clone()) {
                previous.cancel();
            }
        }

        let outcome = self.run_chat(&storage, &req, emit, &token).await;
        self.cancels.write().await.remove(&req.request_id);
        outcome
    }

    pub async fn cancel(&self, request_id: &str) {
        if let Some(token) = self.cancels.read().await.get(request_id) {
            token.cancel();
        }
    }

    async fn run_chat(
        &self,
        storage: &Arc<Storage>,
        req: &AiChatRequest,
        emit: &(dyn Fn(AiEvent) + Send + Sync),
        token: &CancellationToken,
    ) -> Result<AiChatResult, AppError> {
        let settings = storage.get_ai_settings()?;
        let legacy_id = infer_provider_id(&settings.base_url).to_string();
        let active_id = settings
            .active_provider
            .clone()
            .unwrap_or_else(|| legacy_id.clone());
        let api_key =
            load_provider_api_key(storage.clone(), active_id.clone(), active_id == legacy_id)
                .await?;
        if api_key.is_none() && !is_local_endpoint(&settings.base_url) {
            return Err(AppError::Ai(
                "请先在 AI 设置中填写 API Key".to_string(),
            ));
        }
        let url = join_endpoint(&settings.base_url, "chat/completions");

        let body = json!({
            "model": settings.model,
            "messages": build_messages(req),
            "stream": true,
            "temperature": 0.2,
            "tools": tools(),
            "tool_choice": "auto",
        });

        let request = self
            .client
            .post(url)
            .json(&body)
            .timeout(REQUEST_TIMEOUT);
        let response = with_optional_key(request, api_key.as_deref())
            .send()
            .await
            .map_err(|err| AppError::Ai(format!("请求模型服务失败: {err}")))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(AppError::Ai(format!(
                "模型服务返回 {status}: {}",
                extract_error_message(&body)
            )));
        }

        let mut accumulator = StreamAccumulator::default();
        let mut decoder = SseDecoder::default();
        let mut stream = response.bytes_stream();
        let mut finish_reason: Option<String> = None;
        let mut done = false;

        while !done {
            let next = tokio::select! {
                _ = token.cancelled() => return Err(AppError::AiCancelled),
                chunk = stream.next() => chunk,
            };
            let Some(chunk) = next else { break };
            let chunk = chunk.map_err(|err| AppError::Ai(format!("读取响应失败: {err}")))?;

            for payload in decoder.push(&chunk) {
                if payload == "[DONE]" {
                    done = true;
                    break;
                }
                let Ok(value) = serde_json::from_str::<Value>(&payload) else {
                    // Keepalive comments and provider-specific lines are harmless
                    continue;
                };
                if let Some(error) = value.get("error") {
                    return Err(AppError::Ai(extract_error_message(&error.to_string())));
                }
                if let Some(reason) = value
                    .pointer("/choices/0/finish_reason")
                    .and_then(Value::as_str)
                {
                    finish_reason = Some(reason.to_string());
                }
                if let Some(text) = accumulator.push_chunk(&value) {
                    emit(AiEvent::Delta { text });
                }
            }
        }

        // Some servers omit the trailing blank line before closing the stream
        for payload in decoder.finish() {
            if payload == "[DONE]" {
                break;
            }
            if let Ok(value) = serde_json::from_str::<Value>(&payload) {
                if let Some(text) = accumulator.push_chunk(&value) {
                    emit(AiEvent::Delta { text });
                }
            }
        }

        let (content, tool_calls) = accumulator.finish();
        Ok(AiChatResult {
            content,
            tool_calls,
            finish_reason,
        })
    }
}

async fn load_provider_api_key(
    storage: Arc<Storage>,
    provider_id: String,
    legacy_fallback: bool,
) -> Result<Option<String>, AppError> {
    let key = tokio::task::spawn_blocking(move || {
        storage.ai_provider_api_key(&provider_id, legacy_fallback)
    })
    .await
    .map_err(|err| AppError::Ai(err.to_string()))??;
    Ok(key.filter(|key| !key.trim().is_empty()))
}

/// A local model server (Ollama, LM Studio, …) usually runs without an API key.
fn is_local_endpoint(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]" | "::1" | "0.0.0.0")
    )
}

fn with_optional_key(
    request: reqwest::RequestBuilder,
    api_key: Option<&str>,
) -> reqwest::RequestBuilder {
    match api_key {
        Some(key) => request.bearer_auth(key),
        None => request,
    }
}

/// Builds `{base}/{endpoint}` from a base URL that may already include an
/// endpoint path, which users commonly paste wholesale.
fn join_endpoint(base_url: &str, endpoint: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let base = base.strip_suffix("/chat/completions").unwrap_or(base);
    let base = base.strip_suffix("/models").unwrap_or(base);
    format!("{base}/{endpoint}")
}

fn system_prompt(context: Option<&AiContext>) -> String {
    let mut prompt = String::from(
        "你是一名资深的 Linux 运维助手，正通过 SSH 帮助用户操作一台远程服务器。\n\
         你可以调用 run_command 工具在服务器上执行非交互式 shell 命令。规则：\n\
         1. 每次工具调用只执行一条命令，并用 purpose 简明说明目的。\n\
         2. 命令会先展示给用户，由用户确认后才会执行；如果用户拒绝，不要重复提交同一条命令，改为解释或给出替代方案。\n\
         3. 只使用非交互、可自行结束的命令。对于可能持续输出的命令，必须加超时，例如 timeout 15s journalctl -n 100。\n\
         4. 需要查看目录、进程、日志、服务状态时，先做只读排查，再提出修改。\n\
         5. 涉及删除、覆盖、重启、改配置、改权限等有风险的操作时，先说明影响，并尽量先备份。\n\
         6. 不要打印密码、私钥、token 等敏感内容；如果输出中出现，提醒用户注意。\n\
         7. 命令的输出会包含 stdout、stderr 和退出码一起回传，可能因过长被截断，请以退出码和实际输出为准。\n\
         8. 用简体中文回答，先给结论或要执行的命令，再给必要的解释，保持简洁。\n",
    );
    match context {
        Some(ctx) => {
            if let Some(project) = ctx.project.as_deref().filter(|name| !name.is_empty()) {
                prompt.push_str(&format!("\n当前项目：{project}。"));
            }
            if !ctx.servers.is_empty() {
                prompt.push_str("\n项目内服务器：");
                for server in &ctx.servers {
                    prompt.push_str(&format!(
                        "\n- {}（{}@{}）",
                        server.name, server.username, server.host
                    ));
                }
                prompt.push('\n');
            }
            if let Some(active) = ctx.active_server.as_deref().filter(|name| !name.is_empty()) {
                prompt.push_str(&format!(
                    "\n当前选中的服务器：{active}（{}@{}，主目录 {}，路径 {}）。\n",
                    ctx.username, ctx.host, ctx.home_dir, ctx.current_path
                ));
            } else {
                prompt.push_str(
                    "\n当前没有选中的服务器终端：可以讨论方案，但执行命令前需要用户先选择目标服务器。\n",
                );
            }
            if let Some(ai_username) = ctx.ai_username.as_deref().filter(|name| !name.is_empty()) {
                prompt.push_str(&format!(
                    "\nAI 命令通过独立账号 {ai_username} 执行，不使用人类登录账号 {}。\n",
                    ctx.username
                ));
            } else if !ctx.ai_shared {
                prompt.push_str(
                    "\nAI 被配置为使用独立账号，但当前没有可用的 AI 账号信息；不要声称命令已执行。\n",
                );
            }
        }
        None => prompt.push_str(
            "\n当前没有项目上下文：可以和用户讨论方案、写脚本，但不要在未确认目标主机时执行命令。\n",
        ),
    }
    prompt
}

fn build_messages(req: &AiChatRequest) -> Vec<Value> {
    let mut messages = vec![json!({
        "role": "system",
        "content": system_prompt(req.context.as_ref()),
    })];
    messages.extend(req.messages.iter().cloned());
    messages
}

fn tools() -> Value {
    json!([{
        "type": "function",
        "function": {
            "name": "run_command",
            "description": "在当前 SSH 服务器上执行一条非交互式 shell 命令，返回 stdout、stderr 和退出码。命令会先展示给用户并等待确认后执行。",
            "parameters": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "要执行的完整 shell 命令，例如 df -h 或 systemctl status nginx"
                    },
                    "purpose": {
                        "type": "string",
                        "description": "一句话说明这条命令的目的"
                    },
                    "server": {
                        "type": "string",
                        "description": "可选：目标服务器名称或地址；省略时使用当前选中的服务器。多服务器项目里部署类操作请明确指定。"
                    }
                },
                "required": ["command"]
            }
        }
    }])
}

/// Best-effort human-readable message from an OpenAI-style error body.
fn extract_error_message(body: &str) -> String {
    let trimmed = body.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        let message = value
            .pointer("/error/message")
            .or_else(|| value.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !message.is_empty() {
            return truncate(message, MAX_ERROR_BODY);
        }
    }
    truncate(trimmed, MAX_ERROR_BODY)
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max).collect();
    format!("{head}…")
}

/// Incremental server-sent-events decoder. Works on bytes so a multi-byte
/// character split across two network chunks is not corrupted.
#[derive(Default)]
struct SseDecoder {
    buffer: Vec<u8>,
}

impl SseDecoder {
    fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.buffer.extend_from_slice(bytes);
        let mut payloads = Vec::new();
        while let Some((index, separator_len)) = find_event_boundary(&self.buffer) {
            let block: Vec<u8> = self.buffer.drain(..index + separator_len).collect();
            payloads.extend(parse_event_block(&block[..index]));
        }
        payloads
    }

    /// Flushes a final event that was not followed by a blank line.
    fn finish(&mut self) -> Vec<String> {
        if self.buffer.is_empty() {
            return Vec::new();
        }
        let block = std::mem::take(&mut self.buffer);
        parse_event_block(&block)
    }
}

fn find_event_boundary(buffer: &[u8]) -> Option<(usize, usize)> {
    let mut boundary: Option<(usize, usize)> = None;
    if let Some(index) = find_subslice(buffer, b"\n\n") {
        boundary = Some((index, 2));
    }
    if let Some(index) = find_subslice(buffer, b"\r\n\r\n") {
        if boundary.map_or(true, |(best, _)| index < best) {
            boundary = Some((index, 4));
        }
    }
    boundary
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_event_block(block: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(block);
    let mut payloads = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.trim_start();
            if !data.is_empty() {
                payloads.push(data.to_string());
            }
        }
    }
    payloads
}

#[derive(Default)]
struct PendingToolCall {
    id: String,
    name: String,
    arguments: String,
}

/// Accumulates OpenAI streaming chunks into a final assistant message.
#[derive(Default)]
struct StreamAccumulator {
    content: String,
    calls: BTreeMap<usize, PendingToolCall>,
}

impl StreamAccumulator {
    /// Applies one chunk, returning newly arrived text (if any).
    fn push_chunk(&mut self, chunk: &Value) -> Option<String> {
        let delta = chunk.pointer("/choices/0/delta")?;

        let new_text = delta
            .get("content")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(|text| {
                self.content.push_str(text);
                text.to_string()
            });

        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                let index = call.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let entry = self.calls.entry(index).or_default();
                if let Some(id) = call.get("id").and_then(Value::as_str) {
                    if !id.is_empty() {
                        entry.id = id.to_string();
                    }
                }
                if let Some(function) = call.get("function") {
                    if let Some(name) = function.get("name").and_then(Value::as_str) {
                        if !name.is_empty() {
                            entry.name = name.to_string();
                        }
                    }
                    if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                        entry.arguments.push_str(arguments);
                    }
                }
            }
        }

        new_text
    }

    fn finish(self) -> (String, Vec<AiToolCall>) {
        let calls = self
            .calls
            .into_iter()
            .filter(|(_, call)| !call.name.is_empty())
            .map(|(index, call)| AiToolCall {
                id: if call.id.is_empty() {
                    format!("call_{index}")
                } else {
                    call.id
                },
                name: call.name,
                arguments: call.arguments,
            })
            .collect();
        (self.content, calls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_base_urls_without_duplicating_the_endpoint() {
        assert_eq!(
            join_endpoint("https://api.deepseek.com/v1", "chat/completions"),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            join_endpoint("https://api.openai.com/v1/", "models"),
            "https://api.openai.com/v1/models"
        );
        // A pasted full endpoint is collapsed back to the base
        assert_eq!(
            join_endpoint("https://api.openai.com/v1/chat/completions", "models"),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            join_endpoint("http://localhost:11434/v1/", "chat/completions"),
            "http://localhost:11434/v1/chat/completions"
        );
    }

    #[test]
    fn detects_local_model_endpoints() {
        assert!(is_local_endpoint("http://localhost:11434/v1"));
        assert!(is_local_endpoint("http://127.0.0.1:1234/v1"));
        assert!(is_local_endpoint("http://[::1]:8080/v1"));
        assert!(!is_local_endpoint("https://api.openai.com/v1"));
        assert!(!is_local_endpoint("https://api.deepseek.com/v1"));
        // A lookalike host must not be treated as local
        assert!(!is_local_endpoint("http://localhost.evil.example/v1"));
        assert!(!is_local_endpoint("not a url"));
    }

    #[test]
    fn decodes_sse_events_across_chunk_boundaries() {
        let mut decoder = SseDecoder::default();
        assert!(decoder.push(b"data: {\"a\":1}\n").is_empty());
        assert_eq!(
            decoder.push(b"\ndata: [DONE]\n\n"),
            vec!["{\"a\":1}".to_string(), "[DONE]".to_string()]
        );

        // CRLF separators are accepted too
        assert_eq!(
            decoder.push(b"data: {\"b\":2}\r\n\r\n"),
            vec!["{\"b\":2}".to_string()]
        );
        // A trailing event without a blank line is still flushed
        assert!(decoder.push(b"data: {\"c\":3}").is_empty());
        assert_eq!(decoder.finish(), vec!["{\"c\":3}".to_string()]);
        assert!(decoder.finish().is_empty());
    }

    #[test]
    fn keeps_multibyte_characters_intact_when_split_across_chunks() {
        let payload = "data: {\"text\":\"你好\"}\n\n";
        let bytes = payload.as_bytes();
        let split = payload.find('你').unwrap() + 1; // inside the first Chinese character
        let mut decoder = SseDecoder::default();
        assert!(decoder.push(&bytes[..split]).is_empty());
        let events = decoder.push(&bytes[split..]);
        assert_eq!(events.len(), 1);
        let value: Value = serde_json::from_str(&events[0]).unwrap();
        assert_eq!(value["text"], "你好");
    }

    #[test]
    fn assembles_streamed_tool_calls() {
        let mut accumulator = StreamAccumulator::default();
        let chunk = json!({
            "choices": [{"delta": {"content": "", "tool_calls": [
                {"index": 0, "id": "call_1", "function": {"name": "run_command", "arguments": "{\"comm"}}
            ]}}]
        });
        assert_eq!(accumulator.push_chunk(&chunk), None);
        accumulator.push_chunk(&json!({
            "choices": [{"delta": {"content": "先看看磁盘。", "tool_calls": [
                {"index": 0, "function": {"arguments": "and\":\"df -h\",\"purpose\":\"查看磁盘\"}"}}
            ]}}]
        }));
        let (content, calls) = accumulator.finish();
        assert_eq!(content, "先看看磁盘。");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].name, "run_command");
        assert_eq!(calls[0].arguments, "{\"command\":\"df -h\",\"purpose\":\"查看磁盘\"}");
    }

    #[test]
    fn extracts_provider_error_messages() {
        assert_eq!(
            extract_error_message(r#"{"error":{"message":"Incorrect API key"}}"#),
            "Incorrect API key"
        );
        assert_eq!(extract_error_message("plain failure"), "plain failure");
        assert!(extract_error_message(&"x".repeat(2000)).ends_with('…'));
    }

    /// End-to-end check against a throwaway HTTP server: request shaping,
    /// bearer auth, SSE decoding and tool-call accumulation.
    #[tokio::test]
    async fn streams_deltas_and_accumulates_tool_calls_over_http() {
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request: Vec<u8> = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let read = socket.read(&mut buf).await.unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..read]);
                if let Some(head_end) = find_subslice(&request, b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&request[..head_end]).to_lowercase();
                    let content_length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if request.len() >= head_end + 4 + content_length {
                        break;
                    }
                }
            }

            let head = String::from_utf8_lossy(&request).to_lowercase();
            assert!(head.contains("authorization: bearer test-key"), "{head}");
            assert!(head.contains("mock-model"));
            assert!(head.contains("\"stream\":true"));
            assert!(head.contains("\"tools\""));

            let chunk_one = json!({"choices": [{"delta": {"content": "先看看"}}]}).to_string();
            let chunk_two = json!({"choices": [{"delta": {"tool_calls": [{
                "index": 0,
                "id": "call_1",
                "function": {
                    "name": "run_command",
                    "arguments": "{\"command\":\"df -h\",\"purpose\":\"查看磁盘\"}"
                }
            }]}}]})
            .to_string();
            let chunk_three =
                json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}).to_string();
            let body = format!(
                "data: {chunk_one}\n\ndata: {chunk_two}\n\ndata: {chunk_three}\n\ndata: [DONE]\n\n"
            );

            let response_head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            socket.write_all(response_head.as_bytes()).await.unwrap();
            // Deliberately split the stream at arbitrary byte offsets
            for chunk in body.as_bytes().chunks(11) {
                socket.write_all(chunk).await.unwrap();
                socket.flush().await.unwrap();
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            let _ = socket.shutdown().await;
        });

        let dir = std::env::temp_dir().join(format!("flux-ssh-ai-{}", uuid::Uuid::new_v4()));
        let storage = Arc::new(Storage::new(dir.clone()).unwrap());
        storage
            .save_ai_settings(&format!("http://{addr}/v1"), "mock-model")
            .unwrap();
        storage.set_ai_api_key("test-key").unwrap();

        let deltas = Arc::new(Mutex::new(String::new()));
        let collector = deltas.clone();
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            AiService::new().chat(
                storage,
                AiChatRequest {
                    request_id: "req-test".to_string(),
                    messages: vec![json!({"role": "user", "content": "磁盘满了吗"})],
                    context: None,
                },
                &|event| {
                    let AiEvent::Delta { text } = event;
                    collector.lock().unwrap().push_str(&text);
                },
            ),
        )
        .await
        .expect("chat timed out")
        .expect("chat failed");

        let _ = server.await;
        assert_eq!(&*deltas.lock().unwrap(), "先看看");
        assert_eq!(result.content, "先看看");
        assert_eq!(result.tool_calls.len(), 1);
        assert_eq!(result.tool_calls[0].id, "call_1");
        assert_eq!(result.tool_calls[0].name, "run_command");
        let arguments: Value = serde_json::from_str(&result.tool_calls[0].arguments).unwrap();
        assert_eq!(arguments["command"], "df -h");
        assert_eq!(result.finish_reason.as_deref(), Some("tool_calls"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
