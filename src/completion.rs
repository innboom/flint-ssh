use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use regex::Regex;

use crate::models::{CommandScope, CustomCommand};

pub const SEED_COMMANDS: &[&str] = &[
    "alias", "apk", "apt", "apt-get", "at", "awk", "bash", "blkid", "brew", "btop", "cal",
    "cargo", "cat", "cd", "chgrp", "chmod", "chown", "clear", "cmp", "cp", "crontab", "curl",
    "cut", "date", "dd", "df", "diff", "dig", "dmesg", "dnf", "docker", "docker-compose", "dpkg",
    "du", "echo", "egrep", "env", "exit", "export", "fd", "fdisk", "file", "find", "free", "fsck",
    "fzf", "gcc", "gh", "git", "go", "grep", "gunzip", "gzip", "head", "helm", "history", "host",
    "hostname", "hostnamectl", "htop", "id", "ifconfig", "iostat", "ip", "iptables", "journalctl",
    "jq", "kill", "killall", "kubectl", "last", "less", "ln", "ls", "lsblk", "lscpu", "lsmod",
    "lsof", "make", "man", "mkdir", "mkfs", "mount", "mpstat", "mv", "mysql", "nano", "nc",
    "netstat", "nginx", "nice", "nl", "node", "nohup", "npm", "npx", "nslookup", "nvim", "open",
    "openssl", "pacman", "passwd", "pbcopy", "pbpaste", "pgrep", "pidof", "ping", "pip", "pip3",
    "pkill", "pm2", "pnpm", "podman", "poweroff", "printf", "ps", "psql", "pwd", "python",
    "python3", "readlink", "reboot", "redis-cli", "renice", "rg", "rm", "rmdir", "rpm", "rsync",
    "sar", "scp", "screen", "sed", "service", "shutdown", "sleep", "snap", "sort", "source",
    "sqlite3", "ss", "ssh", "ssh-keygen", "stat", "strace", "su", "sudo", "sysctl", "systemctl",
    "tail", "tar", "tcpdump", "tee", "telnet", "tmux", "top", "touch", "tr", "traceroute", "tree",
    "ufw", "umount", "uname", "uniq", "unzip", "uptime", "useradd", "userdel", "usermod", "vi",
    "vim", "vmstat", "w", "watch", "wc", "wget", "which", "who", "whoami", "xargs", "yarn", "yum",
    "zip", "zsh", "zypper",
];

static COMMON_SET: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| SEED_COMMANDS.iter().copied().collect());
use std::collections::HashSet;

static COMMAND_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_.+-]*$").unwrap());
static WRAPPER_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:sudo|nohup|watch|time|env|command|which|man|xargs|doas)\s+").unwrap()
});
static BOUNDARY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:&&|\|\||[|;])\s*").unwrap());

const MAX_RECENT_COMMANDS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandContext {
    pub leading: String,
    pub prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSuggestion {
    pub key: String,
    pub label: String,
    pub command: String,
    pub detail: Option<String>,
    pub custom: bool,
    pub recent: bool,
    pub replace: bool,
}

pub struct RecentCommandStore {
    path: PathBuf,
    items: Mutex<Vec<String>>,
}

impl RecentCommandStore {
    pub fn load(app_data_dir: &Path) -> Self {
        let path = app_data_dir.join("recent_commands.json");
        let items = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .map(|list| {
                list.into_iter()
                    .filter(|item| COMMAND_TOKEN_RE.is_match(item))
                    .take(MAX_RECENT_COMMANDS)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            path,
            items: Mutex::new(items),
        }
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.items.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn record(&self, line_buffer: &str) {
        let trimmed = line_buffer.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(mut list) = self.items.lock() else {
            return;
        };
        let mut changed = false;
        let segment_split = Regex::new(r"&&|\|\||[|;]").unwrap();
        for raw_segment in segment_split.split(trimmed) {
            let mut rest = raw_segment.trim();
            if rest.is_empty() {
                continue;
            }
            let initial = rest.split_whitespace().next().unwrap_or("");
            if COMMAND_TOKEN_RE.is_match(initial) {
                push_recent_token(initial, &mut list);
                changed = true;
            }
            while let Some(m) = WRAPPER_PREFIX_RE.find(rest) {
                rest = rest[m.end()..].trim_start();
            }
            let unwrapped = rest.split_whitespace().next().unwrap_or("");
            if !unwrapped.is_empty() && unwrapped != initial && COMMAND_TOKEN_RE.is_match(unwrapped)
            {
                push_recent_token(unwrapped, &mut list);
                changed = true;
            }
        }
        if !changed {
            return;
        }
        list.truncate(MAX_RECENT_COMMANDS);
        if let Ok(json) = serde_json::to_string(&*list) {
            let _ = std::fs::write(&self.path, json);
        }
    }
}

fn push_recent_token(token: &str, list: &mut Vec<String>) {
    if !COMMAND_TOKEN_RE.is_match(token) {
        return;
    }
    if let Some(pos) = list.iter().position(|item| item == token) {
        list.remove(pos);
    }
    list.insert(0, token.to_string());
}

pub fn extract_command_context(line_buffer: &str) -> Option<CommandContext> {
    if line_buffer.is_empty()
        || line_buffer
            .chars()
            .last()
            .is_some_and(|c| c.is_whitespace())
    {
        return None;
    }

    let mut split_index = 0;
    for m in BOUNDARY_RE.find_iter(line_buffer) {
        split_index = m.end();
    }

    let mut leading = line_buffer[..split_index].to_string();
    let mut rest = &line_buffer[split_index..];

    let trimmed_rest = rest.trim_start();
    let ws_len = rest.len() - trimmed_rest.len();
    if ws_len > 0 {
        leading.push_str(&rest[..ws_len]);
        rest = trimmed_rest;
    }

    while let Some(m) = WRAPPER_PREFIX_RE.find(rest) {
        leading.push_str(m.as_str());
        rest = &rest[m.end()..];
    }

    if !COMMAND_TOKEN_RE.is_match(rest) {
        return None;
    }
    Some(CommandContext {
        leading,
        prefix: rest.to_string(),
    })
}

pub fn seed_commands() -> Vec<String> {
    SEED_COMMANDS.iter().map(|s| (*s).to_string()).collect()
}

pub fn merge_commands(base: &[String], extra: &[String]) -> Vec<String> {
    let mut set: BTreeSet<String> = base.iter().cloned().collect();
    for item in extra {
        set.insert(item.clone());
    }
    set.into_iter().collect()
}

pub fn parse_command_list(stdout: &str) -> Vec<String> {
    let mut set = BTreeSet::new();
    for line in stdout.lines() {
        let name = line.trim();
        if COMMAND_TOKEN_RE.is_match(name) {
            set.insert(name.to_string());
        }
    }
    set.into_iter().collect()
}

fn first_word(command: &str) -> &str {
    command.split_whitespace().next().unwrap_or("")
}

pub fn filter_command_suggestions(
    builtins: &[String],
    custom: &[CustomCommand],
    recent_list: &[String],
    prefix: &str,
    server_profile_id: Option<&str>,
    limit: usize,
) -> Vec<CommandSuggestion> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let query = prefix.to_lowercase();
    let recent_index: HashMap<&str, usize> = recent_list
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();

    struct Ranked {
        suggestion: CommandSuggestion,
        tier: u8,
        recent_rank: usize,
    }
    let mut ranked = Vec::new();

    for item in custom {
        if item.scope == CommandScope::Server {
            let Some(pid) = server_profile_id else {
                continue;
            };
            if !item.server_ids.iter().any(|id| id == pid) {
                continue;
            }
        }
        let word = first_word(&item.command);
        let alias_lower = item.alias.to_lowercase();
        let alias_match = !item.alias.is_empty() && alias_lower.starts_with(&query);
        let command_match = word.to_lowercase().starts_with(&query);
        if !alias_match && !command_match {
            continue;
        }
        let label = if item.alias.is_empty() {
            word.to_string()
        } else {
            item.alias.clone()
        };
        let is_exact_alias = !item.alias.is_empty() && alias_lower == query;
        ranked.push(Ranked {
            tier: if is_exact_alias { 0 } else { 1 },
            recent_rank: usize::MAX,
            suggestion: CommandSuggestion {
                key: format!("custom:{}", item.id),
                detail: if item.command == label {
                    None
                } else {
                    Some(item.command.clone())
                },
                label,
                command: item.command.clone(),
                custom: true,
                recent: false,
                replace: true,
            },
        });
    }

    for command in builtins {
        let lower = command.to_lowercase();
        if !lower.starts_with(&query) {
            continue;
        }
        let recent_rank = recent_index.get(command.as_str()).copied();
        let is_recent = recent_rank.is_some();
        let is_exact = lower == query;
        let is_common = COMMON_SET.contains(command.as_str());
        let tier = if is_recent {
            2
        } else if is_exact {
            3
        } else if is_common {
            4
        } else {
            5
        };
        ranked.push(Ranked {
            tier,
            recent_rank: recent_rank.unwrap_or(usize::MAX),
            suggestion: CommandSuggestion {
                key: format!("builtin:{command}"),
                label: command.clone(),
                command: command.clone(),
                detail: None,
                custom: false,
                recent: is_recent,
                replace: !command.starts_with(prefix),
            },
        });
    }

    ranked.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| {
                if a.tier == 2 {
                    a.recent_rank.cmp(&b.recent_rank)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| {
                if a.tier > 1 {
                    a.suggestion.label.len().cmp(&b.suggestion.label.len())
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| a.suggestion.label.cmp(&b.suggestion.label))
    });

    let sliced: Vec<CommandSuggestion> = ranked.into_iter().take(limit).map(|r| r.suggestion).collect();
    if sliced.len() == 1 && !sliced[0].custom && sliced[0].command == prefix {
        return Vec::new();
    }
    sliced
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_context_past_wrappers_and_pipes() {
        assert_eq!(
            extract_command_context("ls -la | sudo sys"),
            Some(CommandContext {
                leading: "ls -la | sudo ".to_string(),
                prefix: "sys".to_string(),
            })
        );
        assert_eq!(extract_command_context("ls -la "), None);
    }

    #[test]
    fn ranks_custom_then_recent_then_builtins() {
        let builtins = seed_commands();
        let custom = vec![CustomCommand {
            id: "c1".to_string(),
            alias: "sys-nginx".to_string(),
            command: "systemctl status nginx".to_string(),
            scope: CommandScope::Global,
            server_ids: vec![],
            created_at: String::new(),
            updated_at: String::new(),
        }];
        let recent = vec!["sysctl".to_string()];
        let out = filter_command_suggestions(&builtins, &custom, &recent, "sys", None, 10);
        assert_eq!(out[0].label, "sys-nginx");
        assert_eq!(out[1].label, "sysctl");
        assert!(out.iter().any(|s| s.label == "systemctl"));
    }
}
