use std::collections::{HashSet, VecDeque};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::i18n::Msg;
use crate::models::ExecResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderCategory {
    Cloud,
    Local,
    Custom,
}

#[derive(Debug, Clone, Copy)]
pub struct AiProviderPreset {
    pub id: &'static str,
    pub name: Msg,
    pub short: &'static str,
    pub category: ProviderCategory,
    pub base_url: &'static str,
    pub default_model: &'static str,
    pub models: &'static [&'static str],
    pub keywords: &'static [&'static str],
    pub host_matches: &'static [&'static str],
}

pub const AI_PROVIDERS: &[AiProviderPreset] = &[
    AiProviderPreset {
        id: "deepseek",
        name: Msg::AiSettingsPresetDeepseek,
        short: "DS",
        category: ProviderCategory::Cloud,
        base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
        models: &["deepseek-chat", "deepseek-reasoner"],
        keywords: &["deepseek", "ds", "深度求索"],
        host_matches: &["deepseek"],
    },
    AiProviderPreset {
        id: "openai",
        name: Msg::AiSettingsPresetOpenai,
        short: "OA",
        category: ProviderCategory::Cloud,
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-4.1-mini",
        models: &["gpt-4.1", "gpt-4.1-mini", "gpt-4o", "gpt-4o-mini", "o3-mini"],
        keywords: &["openai", "gpt", "chatgpt", "o3"],
        host_matches: &["api.openai.com"],
    },
    AiProviderPreset {
        id: "gemini",
        name: Msg::AiSettingsPresetGemini,
        short: "GM",
        category: ProviderCategory::Cloud,
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_model: "gemini-2.5-flash",
        models: &["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.0-flash"],
        keywords: &["google", "gemini"],
        host_matches: &["generativelanguage.googleapis.com"],
    },
    AiProviderPreset {
        id: "openrouter",
        name: Msg::AiSettingsPresetOpenrouter,
        short: "OR",
        category: ProviderCategory::Cloud,
        base_url: "https://openrouter.ai/api/v1",
        default_model: "anthropic/claude-sonnet-4",
        models: &[
            "anthropic/claude-sonnet-4",
            "openai/gpt-4.1",
            "google/gemini-2.5-pro",
            "deepseek/deepseek-chat-v3-0324",
        ],
        keywords: &["openrouter", "claude", "anthropic", "aggregator"],
        host_matches: &["openrouter.ai"],
    },
    AiProviderPreset {
        id: "siliconflow",
        name: Msg::AiSettingsPresetSiliconflow,
        short: "SF",
        category: ProviderCategory::Cloud,
        base_url: "https://api.siliconflow.cn/v1",
        default_model: "deepseek-ai/DeepSeek-V3",
        models: &[
            "deepseek-ai/DeepSeek-V3",
            "deepseek-ai/DeepSeek-R1",
            "Qwen/Qwen2.5-72B-Instruct",
        ],
        keywords: &["siliconflow", "硅基流动", "qwen", "deepseek"],
        host_matches: &["siliconflow"],
    },
    AiProviderPreset {
        id: "dashscope",
        name: Msg::AiSettingsPresetDashscope,
        short: "QW",
        category: ProviderCategory::Cloud,
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        default_model: "qwen-plus",
        models: &["qwen-max", "qwen-plus", "qwen-turbo", "qwen-coder-plus"],
        keywords: &["aliyun", "dashscope", "bailian", "qwen", "阿里云", "百炼", "通义千问"],
        host_matches: &["dashscope.aliyuncs.com"],
    },
    AiProviderPreset {
        id: "volcengine",
        name: Msg::AiSettingsPresetVolcengine,
        short: "ARK",
        category: ProviderCategory::Cloud,
        base_url: "https://ark.cn-beijing.volces.com/api/v3",
        default_model: "doubao-1-5-pro-32k-250115",
        models: &[
            "doubao-1-5-pro-32k-250115",
            "deepseek-v3-250324",
            "deepseek-r1-250120",
        ],
        keywords: &["volcengine", "volces", "ark", "doubao", "火山引擎", "豆包", "方舟"],
        host_matches: &["volces.com"],
    },
    AiProviderPreset {
        id: "zhipu",
        name: Msg::AiSettingsPresetZhipu,
        short: "ZP",
        category: ProviderCategory::Cloud,
        base_url: "https://open.bigmodel.cn/api/paas/v4",
        default_model: "glm-4-plus",
        models: &["glm-4-plus", "glm-4-air", "glm-4-flash"],
        keywords: &["zhipu", "glm", "bigmodel", "智谱", "清言"],
        host_matches: &["bigmodel.cn"],
    },
    AiProviderPreset {
        id: "moonshot",
        name: Msg::AiSettingsPresetMoonshot,
        short: "KM",
        category: ProviderCategory::Cloud,
        base_url: "https://api.moonshot.cn/v1",
        default_model: "moonshot-v1-32k",
        models: &["moonshot-v1-32k", "moonshot-v1-8k", "moonshot-v1-128k"],
        keywords: &["moonshot", "kimi", "月之暗面"],
        host_matches: &["moonshot.cn"],
    },
    AiProviderPreset {
        id: "minimax",
        name: Msg::AiSettingsPresetMinimax,
        short: "MM",
        category: ProviderCategory::Cloud,
        base_url: "https://api.minimax.chat/v1",
        default_model: "MiniMax-Text-01",
        models: &["MiniMax-Text-01", "abab6.5s-chat"],
        keywords: &["minimax", "abab"],
        host_matches: &["minimax"],
    },
    AiProviderPreset {
        id: "xai",
        name: Msg::AiSettingsPresetXai,
        short: "xA",
        category: ProviderCategory::Cloud,
        base_url: "https://api.x.ai/v1",
        default_model: "grok-3-mini",
        models: &["grok-3", "grok-3-mini", "grok-2-latest"],
        keywords: &["xai", "grok"],
        host_matches: &["api.x.ai"],
    },
    AiProviderPreset {
        id: "groq",
        name: Msg::AiSettingsPresetGroq,
        short: "GQ",
        category: ProviderCategory::Cloud,
        base_url: "https://api.groq.com/openai/v1",
        default_model: "llama-3.3-70b-versatile",
        models: &[
            "llama-3.3-70b-versatile",
            "deepseek-r1-distill-llama-70b",
            "qwen-qwq-32b",
        ],
        keywords: &["groq", "llama"],
        host_matches: &["api.groq.com"],
    },
    AiProviderPreset {
        id: "ollama",
        name: Msg::AiSettingsPresetOllama,
        short: "OL",
        category: ProviderCategory::Local,
        base_url: "http://localhost:11434/v1",
        default_model: "qwen2.5:14b",
        models: &["qwen2.5:14b", "llama3.1", "deepseek-r1:14b"],
        keywords: &["ollama", "local", "本地"],
        host_matches: &["11434"],
    },
    AiProviderPreset {
        id: "lmstudio",
        name: Msg::AiSettingsPresetLmstudio,
        short: "LM",
        category: ProviderCategory::Local,
        base_url: "http://localhost:1234/v1",
        default_model: "local-model",
        models: &["local-model"],
        keywords: &["lmstudio", "lm studio", "local", "本地"],
        host_matches: &["1234"],
    },
    AiProviderPreset {
        id: "custom",
        name: Msg::AiSettingsPresetCustom,
        short: "API",
        category: ProviderCategory::Custom,
        base_url: "",
        default_model: "",
        models: &[],
        keywords: &["custom", "openai", "proxy", "自定义", "中转"],
        host_matches: &[],
    },
];

pub fn get_provider_preset(id: &str) -> &'static AiProviderPreset {
    AI_PROVIDERS
        .iter()
        .find(|p| p.id == id)
        .unwrap_or(&AI_PROVIDERS[0])
}

pub fn detect_provider(base_url: &str) -> &'static str {
    let trimmed = base_url.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return "deepseek";
    }
    if trimmed.contains(":1234") {
        return "lmstudio";
    }
    if trimmed.contains(":11434") {
        return "ollama";
    }
    for preset in AI_PROVIDERS {
        if matches!(preset.id, "ollama" | "lmstudio" | "custom") {
            continue;
        }
        if preset.host_matches.iter().any(|m| trimmed.contains(m)) {
            return preset.id;
        }
    }
    if trimmed.contains("localhost") || trimmed.contains("127.0.0.1") {
        return "ollama";
    }
    "custom"
}

pub fn is_local_endpoint(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url.trim()) else {
        return false;
    };
    matches!(
        url.host_str(),
        Some("localhost") | Some("127.0.0.1") | Some("[::1]") | Some("0.0.0.0")
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiToolStatus {
    Pending,
    Running,
    Ok,
    Failed,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiToolCallState {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub purpose: String,
    pub status: AiToolStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_approved: Option<bool>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub workspace_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<ExecResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiChatMessage {
    pub id: String,
    pub role: ChatRole,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub tool_calls: Vec<AiToolCallState>,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub stopped: bool,
}

#[derive(Debug, Clone)]
pub struct AiTerminalEntry {
    pub id: String,
    pub session_id: String,
    pub server_name: Option<String>,
    pub command: String,
    pub purpose: String,
    pub status: AiToolStatus,
    pub auto_approved: bool,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i64>,
    pub timed_out: bool,
    pub truncated: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RunCommandArgs {
    pub command: String,
    pub purpose: String,
    pub server: Option<String>,
}

pub fn parse_run_command(raw: &str) -> Option<RunCommandArgs> {
    let val = serde_json::from_str::<Value>(raw).ok()?;
    let command = val.get("command")?.as_str()?.to_string();
    let purpose = val
        .get("purpose")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let server = val
        .get("server")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    Some(RunCommandArgs {
        command,
        purpose,
        server,
    })
}

const READ_ONLY_COMMANDS: &[&str] = &[
    "ls", "dir", "vdir", "cat", "tac", "head", "tail", "wc", "grep", "egrep", "fgrep", "rg", "cut",
    "sort", "uniq", "tr", "nl", "column", "jq", "stat", "file", "du", "df", "lsblk", "blkid",
    "lscpu", "lsmem", "lsmod", "lspci", "lsusb", "lsattr", "nproc", "arch", "free", "uptime",
    "uname", "hostname", "hostnamectl", "whoami", "id", "groups", "who", "w", "users", "last",
    "lastlog", "ps", "pgrep", "pidof", "pstree", "vmstat", "iostat", "mpstat", "sar", "ss",
    "netstat", "ip", "ifconfig", "route", "dig", "nslookup", "host", "getent", "echo", "printf",
    "date", "cal", "which", "whereis", "type", "printenv", "test", "[", "true", "false",
    "journalctl", "dmesg", "systemctl", "service", "find", "git", "docker", "podman", "kubectl",
    "openssl", "dpkg", "rpm", "readlink", "realpath", "basename", "dirname", "md5sum", "sha1sum",
    "sha256sum", "sha512sum", "cksum", "cmp", "diff", "lsof", "fuser", "iptables", "nft", "ufw",
    "ping", "ping6",
];

static READ_ONLY_SET: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| READ_ONLY_COMMANDS.iter().copied().collect());

static INTERPRETER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(^|\s)(eval|exec|source|xargs|watch|nice|timeout|nohup|bash|sh|zsh|fish|dash|python[0-9.]*|perl|ruby|node|php|env|sudo|doas|awk|sed|less|more|man|vi|vim|nano)\b")
        .unwrap()
});

static DEV_NULL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d?>\s*/dev/null\b").unwrap());
static FD_DUP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d?>&\d").unwrap());
static ENV_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*=").unwrap());

static RISKY_COMMAND_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:rm\s+-[a-zA-Z]*[rf][a-zA-Z]*|mkfs(?:\.\w+)?\b|dd\s+if=|shutdown\b|reboot\b|halt\b|poweroff\b|userdel\b|groupdel\b)|:\(\)\s*\{|>\s*/dev/sd")
        .unwrap()
});

static RE_FIND_DANGER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-(delete|exec|execdir|ok|fprint|fprintf|fls)\b").unwrap());
static RE_GIT_DANGER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s-c\s|--exec-path|core\.pager|--pager|GIT_").unwrap());
static RE_GIT_SAFE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s(status|log|diff|show|rev-parse|describe|ls-files|blame|remote\s+(-v|show)|branch\s+(-a|-r|-v|-vv|--list)|tag\s+(-l|--list)|config\s+--get)\b").unwrap()
});
static RE_SYSTEMCTL_SAFE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s(status|is-active|is-enabled|is-failed|list-units|list-unit-files|list-sockets|list-timers|show|cat)\b").unwrap()
});
static RE_SERVICE_SAFE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(--status-all|\bstatus\b)").unwrap());
static RE_JOURNALCTL_DANGER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"--vacuum|--rotate|--flush").unwrap());
static RE_DMESG_DANGER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s(-c|-C|--clear|--read-clear)\b").unwrap());
static RE_CONTAINER_SAFE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s(ps|logs|inspect|stats|images|version|info|top|port|system\s+df)\b").unwrap()
});
static RE_KUBECTL_SAFE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s(get|describe|logs|version|top)\b|config\s+view").unwrap());
static RE_IP_SAFE_OBJ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s(a|addr|address|route|link|neigh|rule)\b").unwrap());
static RE_IP_DANGER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s(add|del|delete|set|flush|change|replace|append)\b").unwrap());
static RE_IPTABLES_SAFE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s(-L|--list)\b").unwrap());
static RE_NFT_SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\blist\b").unwrap());
static RE_UFW_SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bstatus\b").unwrap());
static RE_DATE_DANGER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s(-s|--set)\b").unwrap());
static RE_OPENSSL_DANGER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s(-out|--out)\b").unwrap());
static RE_DPKG_SAFE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s(-l|--list|-s|--status|-L)\b").unwrap());
static RE_RPM_SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s(-q|--query)").unwrap());
static RE_PING_SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s-c\s*\d+").unwrap());

pub fn is_risky_command(command: &str) -> bool {
    RISKY_COMMAND_RE.is_match(command)
}

fn split_shell_segments(source: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = source.chars().peekable();

    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            current.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            current.push(ch);
            continue;
        }
        if ch == '&' && chars.peek() == Some(&'&') {
            chars.next();
            segments.push(std::mem::take(&mut current));
            continue;
        }
        if ch == '|' && chars.peek() == Some(&'|') {
            chars.next();
            segments.push(std::mem::take(&mut current));
            continue;
        }
        if ch == '|' || ch == ';' || ch == '\n' {
            segments.push(std::mem::take(&mut current));
            continue;
        }
        current.push(ch);
    }
    segments.push(current);
    segments
        .into_iter()
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn is_read_only_segment(segment: &str) -> bool {
    let text = DEV_NULL_RE.replace_all(segment.trim(), "");
    let text = FD_DUP_RE.replace_all(&text, "");
    let text = text.trim();
    if text.is_empty() {
        return true;
    }
    if text.contains('>') || text.contains('<') {
        return false;
    }
    if ENV_PREFIX_RE.is_match(text) {
        return false;
    }
    let split_at = text
        .find(|c: char| c.is_whitespace())
        .unwrap_or(text.len());
    let command = &text[..split_at];
    let rest = &text[split_at..];
    if !READ_ONLY_SET.contains(command) {
        return false;
    }
    match command {
        "sort" => !rest.contains("--compress-program"),
        "find" => !RE_FIND_DANGER.is_match(rest),
        "git" => !RE_GIT_DANGER.is_match(rest) && RE_GIT_SAFE.is_match(rest),
        "systemctl" => RE_SYSTEMCTL_SAFE.is_match(rest),
        "service" => RE_SERVICE_SAFE.is_match(rest),
        "journalctl" => !RE_JOURNALCTL_DANGER.is_match(rest),
        "dmesg" => !RE_DMESG_DANGER.is_match(rest),
        "docker" | "podman" => RE_CONTAINER_SAFE.is_match(rest),
        "kubectl" => RE_KUBECTL_SAFE.is_match(rest),
        "ip" => RE_IP_SAFE_OBJ.is_match(rest) && !RE_IP_DANGER.is_match(rest),
        "iptables" => RE_IPTABLES_SAFE.is_match(rest),
        "nft" => RE_NFT_SAFE.is_match(rest),
        "ufw" => RE_UFW_SAFE.is_match(rest),
        "hostnamectl" => !rest.contains("set-hostname"),
        "date" => !RE_DATE_DANGER.is_match(rest),
        "openssl" => !RE_OPENSSL_DANGER.is_match(rest),
        "dpkg" => RE_DPKG_SAFE.is_match(rest),
        "rpm" => RE_RPM_SAFE.is_match(rest),
        "fuser" => !Regex::new(r"\s-k\b").unwrap().is_match(rest),
        "ping" | "ping6" => RE_PING_SAFE.is_match(rest),
        _ => true,
    }
}

pub fn is_read_only_command(command: &str) -> bool {
    let source = command.trim();
    if source.is_empty() {
        return false;
    }
    if source.contains('`') || source.contains('$') {
        return false;
    }
    if INTERPRETER_RE.is_match(source) {
        return false;
    }
    let segments = split_shell_segments(source);
    !segments.is_empty() && segments.iter().all(|seg| is_read_only_segment(seg))
}

const MAX_TOOL_CONTEXT_CHARS: usize = 12_000;

pub fn tool_result_content(call: &AiToolCallState) -> String {
    if call.command.is_empty() {
        return format!(
            "The tool call \"{}\" was not understood and was not executed. Continue without it and explain.",
            call.name
        );
    }
    if call.status == AiToolStatus::Rejected {
        return format!(
            "The user rejected this command; it was NOT executed.\n$ {}\nDo not submit it again unless the user explicitly asks for it.",
            call.command
        );
    }
    if let Some(err) = &call.error {
        return format!("The command could not be executed:\n$ {}\n{}", call.command, err);
    }
    let Some(result) = &call.result else {
        return "No output.".to_string();
    };

    let mut parts = vec![format!("$ {}", call.command)];
    if !call.workspace_name.is_empty() {
        parts.push(format!("[server] {}", call.workspace_name));
    }
    if !result.stdout.trim().is_empty() {
        parts.push(format!("[stdout]\n{}", result.stdout.trim_end()));
    }
    if !result.stderr.trim().is_empty() {
        parts.push(format!("[stderr]\n{}", result.stderr.trim_end()));
    }
    let exit_str = result
        .exit_code
        .map(|c| c.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    parts.push(format!("[exit code] {exit_str}"));
    if result.truncated {
        parts.push("[note] output was truncated".to_string());
    }
    if result.timed_out {
        parts.push("[note] command timed out and was terminated".to_string());
    }
    let text = parts.join("\n");
    if text.chars().count() > MAX_TOOL_CONTEXT_CHARS {
        let prefix: String = text.chars().take(MAX_TOOL_CONTEXT_CHARS).collect();
        format!("{prefix}\n[note] output trimmed for context")
    } else {
        text
    }
}

pub fn build_wire(messages: &[AiChatMessage]) -> Vec<Value> {
    let mut wire = Vec::new();
    for message in messages {
        if message.role == ChatRole::User {
            if !message.content.trim().is_empty() {
                wire.push(json!({
                    "role": "user",
                    "content": message.content,
                }));
            }
            continue;
        }
        if message.stopped {
            continue;
        }
        let resolved = message.tool_calls.is_empty()
            || message
                .tool_calls
                .iter()
                .all(|call| !matches!(call.status, AiToolStatus::Pending | AiToolStatus::Running));
        if !resolved || (message.content.is_empty() && message.tool_calls.is_empty()) {
            continue;
        }
        let tool_calls: Vec<Value> = message
            .tool_calls
            .iter()
            .map(|call| {
                json!({
                    "id": call.id,
                    "type": "function",
                    "function": {
                        "name": call.name,
                        "arguments": call.arguments,
                    }
                })
            })
            .collect();
        let mut assistant = json!({
            "role": "assistant",
            "content": if message.content.is_empty() { Value::Null } else { json!(message.content) },
        });
        if !tool_calls.is_empty() {
            assistant["tool_calls"] = Value::Array(tool_calls);
        }
        wire.push(assistant);
        for call in &message.tool_calls {
            wire.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": tool_result_content(call),
            }));
        }
    }
    wire
}

pub fn normalize_chat_messages(raw: &[Value]) -> Vec<AiChatMessage> {
    let mut messages = Vec::new();
    for item in raw {
        let Ok(mut msg) = serde_json::from_value::<AiChatMessage>(item.clone()) else {
            continue;
        };
        if msg.id.trim().is_empty() {
            msg.id = uuid::Uuid::new_v4().to_string();
        }
        msg.streaming = false;
        for call in &mut msg.tool_calls {
            if call.status == AiToolStatus::Running {
                call.status = AiToolStatus::Failed;
            }
        }
        messages.push(msg);
    }
    messages
}

pub fn chat_title_from(messages: &[AiChatMessage], fallback: &str) -> String {
    let Some(first) = messages
        .iter()
        .find(|m| m.role == ChatRole::User && !m.content.trim().is_empty())
    else {
        return fallback.to_string();
    };
    let normalized: String = first.content.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let head: String = chars.by_ref().take(36).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub fn entries_from_messages(messages: &[AiChatMessage]) -> Vec<AiTerminalEntry> {
    let mut list = VecDeque::new();
    for message in messages {
        for call in &message.tool_calls {
            if call.command.is_empty() {
                continue;
            }
            list.push_back(AiTerminalEntry {
                id: call.id.clone(),
                session_id: call.session_id.clone().unwrap_or_default(),
                server_name: if call.workspace_name.is_empty() {
                    None
                } else {
                    Some(call.workspace_name.clone())
                },
                command: call.command.clone(),
                purpose: call.purpose.clone(),
                status: call.status,
                auto_approved: call.auto_approved.unwrap_or(false),
                stdout: call
                    .result
                    .as_ref()
                    .map(|r| r.stdout.clone())
                    .unwrap_or_default(),
                stderr: call
                    .result
                    .as_ref()
                    .map(|r| r.stderr.clone())
                    .unwrap_or_default(),
                exit_code: call.result.as_ref().and_then(|r| r.exit_code),
                timed_out: call.result.as_ref().is_some_and(|r| r.timed_out),
                truncated: call.result.as_ref().is_some_and(|r| r.truncated),
                error: call.error.clone(),
            });
            if list.len() > 100 {
                list.pop_front();
            }
        }
    }
    list.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_guard_matches_frontend_policy() {
        assert!(is_read_only_command("df -h && free -m | head -n 5"));
        assert!(is_read_only_command("systemctl status nginx"));
        assert!(!is_read_only_command("systemctl restart nginx"));
        assert!(!is_read_only_command("rm -rf /tmp/foo"));
        assert!(!is_read_only_command("echo $(whoami)"));
        assert!(!is_read_only_command("sudo ls"));
    }

    #[test]
    fn risky_guard_detects_destructive_commands() {
        assert!(is_risky_command("rm -rf /var/log"));
        assert!(is_risky_command("dd if=/dev/zero of=/dev/sda"));
        assert!(!is_risky_command("ls -la /var/log"));
    }

    #[test]
    fn detects_provider_from_base_url() {
        assert_eq!(detect_provider("https://api.deepseek.com/v1"), "deepseek");
        assert_eq!(detect_provider("http://localhost:11434/v1"), "ollama");
        assert_eq!(detect_provider("http://127.0.0.1:1234/v1"), "lmstudio");
        assert_eq!(detect_provider("https://my-proxy.example.com/v1"), "custom");
    }
}
