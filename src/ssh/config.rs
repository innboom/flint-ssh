//! Reader for the user's `~/.ssh/config`. It resolves each explicit `Host`
//! alias the way OpenSSH does — the first value obtained wins and `Host *`
//! fills in defaults — far enough to prefill a server profile: address, port,
//! login and identity files. `Match` blocks and every other option stay with
//! `ssh` itself.

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::models::{local_username, SshConfigHost, SshConfigHosts};
use crate::ssh::local::local_home_dir;

/// OpenSSH's limit on nested `Include` directives.
const MAX_INCLUDE_DEPTH: usize = 16;
/// Larger files are skipped so a stray `Include` cannot stall the UI thread.
const MAX_FILE_BYTES: usize = 1024 * 1024;
/// Options that change how `ssh` reaches or authenticates to a host. They are
/// reported per host so the UI can warn that an imported profile drops them.
const BEHAVIOR_OPTIONS: [&str; 6] = [
    "ProxyJump",
    "ProxyCommand",
    "CertificateFile",
    "SecurityKeyProvider",
    "PKCS11Provider",
    "RemoteCommand",
];

/// The options between two `Host`/`Match` lines, in file order.
struct Block {
    /// Patterns after `Host`. Empty for a `Match` block, which therefore never matches.
    patterns: Vec<String>,
    /// Keyword as written (compared case-insensitively) and its arguments.
    options: Vec<(String, Vec<String>)>,
}

struct Parser {
    /// `~/.ssh`. Relative `Include` paths resolve against it, as in OpenSSH,
    /// and so do relative `IdentityFile` paths, which would otherwise depend
    /// on the working directory.
    ssh_dir: PathBuf,
    home: PathBuf,
    local_user: String,
    /// The first block collects options that precede any `Host` line; OpenSSH
    /// applies those to every host.
    blocks: Vec<Block>,
    match_ignored: bool,
}

/// Reads `~/.ssh/config`. A missing file is not an error: it simply has no hosts.
pub fn read_ssh_config() -> SshConfigHosts {
    let home = PathBuf::from(local_home_dir());
    let path = home.join(".ssh").join("config");
    let mut parser = Parser::new(home.join(".ssh"), home, local_username());
    parser.parse_file(&path, 0);
    parser.finish(&path)
}

impl Parser {
    fn new(ssh_dir: PathBuf, home: PathBuf, local_user: String) -> Self {
        Self {
            ssh_dir,
            home,
            local_user,
            blocks: vec![Block {
                patterns: vec!["*".to_string()],
                options: Vec::new(),
            }],
            match_ignored: false,
        }
    }

    fn finish(self, path: &Path) -> SshConfigHosts {
        let aliases = self.aliases();
        SshConfigHosts {
            path: native(path.to_path_buf()).to_string_lossy().into_owned(),
            hosts: aliases.iter().map(|alias| self.resolve(alias)).collect(),
            match_ignored: self.match_ignored,
        }
    }

    fn parse_file(&mut self, path: &Path, depth: usize) {
        if depth > MAX_INCLUDE_DEPTH {
            return;
        }
        if let Some(text) = read_limited(path) {
            self.parse_text(&text, depth);
        }
    }

    /// Inlines `Include`d files where the directive appears, as OpenSSH does.
    fn parse_text(&mut self, text: &str, depth: usize) {
        for line in text.trim_start_matches('\u{feff}').lines() {
            let mut words = tokenize(line).into_iter();
            let Some(keyword) = words.next() else {
                continue;
            };
            if keyword.eq_ignore_ascii_case("Host") {
                self.blocks.push(Block {
                    patterns: words.collect(),
                    options: Vec::new(),
                });
            } else if keyword.eq_ignore_ascii_case("Match") {
                self.match_ignored = true;
                self.blocks.push(Block {
                    patterns: Vec::new(),
                    options: Vec::new(),
                });
            } else if keyword.eq_ignore_ascii_case("Include") {
                for pattern in words {
                    for file in include_targets(&self.expand_path(&pattern, "")) {
                        self.parse_file(&file, depth + 1);
                    }
                }
            } else {
                self.blocks
                    .last_mut()
                    .expect("always at least one block")
                    .options
                    .push((keyword, words.collect()));
            }
        }
    }

    /// Explicit names from `Host` lines, i.e. patterns without a glob or `!`.
    fn aliases(&self) -> Vec<String> {
        let mut aliases: Vec<String> = Vec::new();
        for pattern in self.blocks.iter().flat_map(|block| &block.patterns) {
            if is_literal(pattern)
                && !aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(pattern))
            {
                aliases.push(pattern.clone());
            }
        }
        aliases
    }

    /// The options that apply to `alias`, flattened in file order.
    fn applied<'a>(&'a self, alias: &str) -> Vec<(&'a str, &'a [String])> {
        self.blocks
            .iter()
            .filter(|block| block_matches(&block.patterns, alias))
            .flat_map(|block| &block.options)
            .map(|(keyword, args)| (keyword.as_str(), args.as_slice()))
            .collect()
    }

    fn resolve(&self, alias: &str) -> SshConfigHost {
        let applied = self.applied(alias);
        // OpenSSH keeps the first value obtained for an option.
        let first = |name: &str| {
            applied
                .iter()
                .find(|(keyword, _)| keyword.eq_ignore_ascii_case(name))
                .and_then(|(_, args)| args.first())
        };

        let host_name = first("HostName")
            .map_or_else(|| alias.to_string(), |raw| self.expand_tokens(raw, alias));
        let port = first("Port").and_then(|raw| raw.parse().ok()).unwrap_or(22);
        let user = first("User").map_or_else(
            || self.local_user.clone(),
            |raw| self.expand_tokens(raw, &host_name),
        );
        // Unlike other options, IdentityFile lines add up.
        let identity_files = applied
            .iter()
            .filter(|(keyword, _)| keyword.eq_ignore_ascii_case("IdentityFile"))
            .flat_map(|(_, args)| args.iter())
            .map(|raw| self.expand_path(raw, &host_name))
            .filter_map(|path| path.into_os_string().into_string().ok())
            .collect();

        let mut skipped: Vec<String> = Vec::new();
        for (keyword, _) in &applied {
            if BEHAVIOR_OPTIONS
                .iter()
                .any(|name| keyword.eq_ignore_ascii_case(name))
                && !skipped
                    .iter()
                    .any(|seen| seen.eq_ignore_ascii_case(keyword))
            {
                skipped.push(keyword.to_string());
            }
        }

        SshConfigHost {
            alias: alias.to_string(),
            host_name,
            port,
            user,
            identity_files,
            skipped,
        }
    }

    /// Expands `%%`, `%d` (home directory), `%u` (local user) and `%h` (remote host).
    fn expand_tokens(&self, raw: &str, host: &str) -> String {
        let home = self.home.to_string_lossy();
        let mut out = String::with_capacity(raw.len());
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('%') => out.push('%'),
                Some('d') => out.push_str(&home),
                Some('u') => out.push_str(&self.local_user),
                Some('h') => out.push_str(host),
                Some(other) => {
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            }
        }
        out
    }

    /// Turns a file name from the config into an absolute path: `~` is the
    /// home directory and other relative paths sit in `~/.ssh`.
    fn expand_path(&self, raw: &str, host: &str) -> PathBuf {
        let expanded = self.expand_tokens(raw, host);
        if let Some(rest) = expanded.strip_prefix('~') {
            if rest.is_empty() {
                return native(self.home.clone());
            }
            if let Some(rest) = rest.strip_prefix(['/', '\\']) {
                return native(self.home.join(rest));
            }
        }
        let path = Path::new(&expanded);
        native(if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.ssh_dir.join(path)
        })
    }
}

/// Splits a line into whitespace-separated words. Quoted words keep their
/// whitespace, and an unquoted `#` that starts a word begins a comment.
fn tokenize(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(ending) = quote {
            if c == '\\' && chars.peek() == Some(&ending) {
                chars.next();
                word.get_or_insert_with(String::new).push(ending);
            } else if c == ending {
                quote = None;
            } else {
                word.get_or_insert_with(String::new).push(c);
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                word.get_or_insert_with(String::new);
            }
            ' ' | '\t' | '\r' | '\n' => {
                if let Some(done) = word.take().filter(|done| !done.is_empty()) {
                    words.push(done);
                }
            }
            '#' if word.is_none() => break,
            _ => word.get_or_insert_with(String::new).push(c),
        }
    }
    if let Some(done) = word.take().filter(|done| !done.is_empty()) {
        words.push(done);
    }
    words
}

/// `Host` pattern that names one host rather than a glob or an exclusion.
fn is_literal(pattern: &str) -> bool {
    !pattern.contains(['*', '?', '!'])
}

/// OpenSSH's `match_pattern_list`: an exclusion wins, then any pattern may match.
fn block_matches(patterns: &[String], alias: &str) -> bool {
    if patterns
        .iter()
        .filter(|pattern| pattern.starts_with('!'))
        .any(|pattern| glob_match(&pattern[1..], alias))
    {
        return false;
    }
    patterns
        .iter()
        .filter(|pattern| !pattern.starts_with('!'))
        .any(|pattern| glob_match(pattern, alias))
}

/// Case-insensitive wildcard match on `*` and `?`, as `ssh` matches host patterns.
fn glob_match(pattern: &str, text: &str) -> bool {
    fn matches(pattern: &[char], text: &[char]) -> bool {
        match pattern.split_first() {
            None => text.is_empty(),
            Some(('*', rest)) => {
                matches(rest, text) || (!text.is_empty() && matches(pattern, &text[1..]))
            }
            Some(('?', rest)) => !text.is_empty() && matches(rest, &text[1..]),
            Some((c, rest)) => text.first() == Some(c) && matches(rest, &text[1..]),
        }
    }
    let lower = |s: &str| s.to_lowercase().chars().collect::<Vec<_>>();
    matches(&lower(pattern), &lower(text))
}

/// Files named by an `Include` argument; a literal path is used as is.
fn include_targets(path: &Path) -> Vec<PathBuf> {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    if !name.contains(['*', '?']) {
        return if path.is_file() {
            vec![path.to_path_buf()]
        } else {
            Vec::new()
        };
    }
    let Ok(entries) = std::fs::read_dir(path.parent().unwrap_or(path)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
        })
        .map(|entry| entry.path())
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| glob_match(name, name))
        })
        .collect();
    files.sort();
    files
}

/// Reads UTF-8 leniently: a comment may be in any encoding without breaking the file.
fn read_limited(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_FILE_BYTES {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Uses the platform separator, so that `~/.ssh/id` does not show up as a
/// mixed `C:\Users\me/.ssh/id` on Windows.
fn native(path: PathBuf) -> PathBuf {
    if std::path::MAIN_SEPARATOR == '/' {
        return path;
    }
    PathBuf::from(path.to_string_lossy().replace('/', "\\"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn parser(text: &str) -> Parser {
        let home = std::env::temp_dir().join(format!("flux-ssh-cfg-{}", Uuid::new_v4()));
        let mut parser = Parser::new(home.join(".ssh"), home, "me".to_string());
        parser.parse_text(text, 0);
        parser
    }

    fn hosts(text: &str) -> Vec<SshConfigHost> {
        parser(text).finish(Path::new("config")).hosts
    }

    fn text_of(path: PathBuf) -> String {
        path.into_os_string().into_string().unwrap()
    }

    #[test]
    fn tokenize_keeps_quoted_words_and_stops_at_comments() {
        assert_eq!(tokenize("  Host  web-01  # prod\n"), ["Host", "web-01"]);
        assert_eq!(tokenize("# whole line"), Vec::<String>::new());
        assert_eq!(tokenize(""), Vec::<String>::new());
        assert_eq!(
            tokenize(r#"Host "my server" '#not-a-comment'"#),
            ["Host", "my server", "#not-a-comment"]
        );
        assert_eq!(
            tokenize(r#"IdentityFile "C:\Keys\id #1""#),
            ["IdentityFile", r"C:\Keys\id #1"]
        );
        assert_eq!(tokenize("HostName a#b"), ["HostName", "a#b"]);
    }

    #[test]
    fn glob_match_follows_ssh_host_patterns() {
        assert!(glob_match("*", "anything"));
        assert!(glob_match("Web-*", "web-01"));
        assert!(glob_match("db?", "db1"));
        assert!(!glob_match("db?", "db01"));
        assert!(!glob_match("web", "web-01"));
    }

    #[test]
    fn resolves_each_alias_with_open_ssh_precedence() {
        let hosts = hosts(
            "Host web-01 web-02\n  HostName 10.0.0.5\n  User deploy\n\
             Host web-02\n  Port 2200\n  IdentityFile ~/.ssh/web\n  IdentityFile %d/.ssh/backup\n\
             Host web-01\n  Port 2222\n\
             Host db-*\n  User dba\n\
             Host bare\n  HostName bare.example\n\
             Host * !bare\n  User root\n\
             Host *\n  Port 22\n  User nobody\n  IdentityFile ~/.ssh/default\n",
        );
        let by_alias = |alias: &str| hosts.iter().find(|host| host.alias == alias);

        // Glob and exclusion patterns are not hosts to connect to.
        let names: Vec<&str> = hosts.iter().map(|host| host.alias.as_str()).collect();
        assert_eq!(names, ["web-01", "web-02", "bare"]);

        let web_01 = by_alias("web-01").unwrap();
        assert_eq!(
            (web_01.host_name.as_str(), web_01.port, web_01.user.as_str()),
            ("10.0.0.5", 2222, "deploy")
        );
        assert_eq!(web_01.identity_files.len(), 1);

        let web_02 = by_alias("web-02").unwrap();
        assert_eq!((web_02.port, web_02.user.as_str()), (2200, "deploy"));
        assert_eq!(web_02.identity_files.len(), 3);

        // Excluded from `Host * !bare`, so it falls through to the later block.
        let bare = by_alias("bare").unwrap();
        assert_eq!(
            (bare.host_name.as_str(), bare.port, bare.user.as_str()),
            ("bare.example", 22, "nobody")
        );
    }

    #[test]
    fn falls_back_to_ssh_defaults_and_reports_dropped_options() {
        let hosts = hosts(
            "Host solo\n  ProxyJump bastion\n  ProxyCommand nc %h 22\n  ProxyJump other\n  Compression yes\n",
        );
        assert_eq!(
            hosts,
            vec![SshConfigHost {
                alias: "solo".to_string(),
                host_name: "solo".to_string(),
                port: 22,
                user: "me".to_string(),
                identity_files: Vec::new(),
                skipped: vec!["ProxyJump".to_string(), "ProxyCommand".to_string()],
            }]
        );
    }

    #[test]
    fn expands_identity_paths_to_absolute_ones() {
        let parser = parser(
            "Host a\n  IdentityFile ~/.ssh/id\n  IdentityFile %d/.ssh/id2\n  IdentityFile relative_key\n",
        );
        let home = parser.home.clone();
        let host = parser.resolve("a");
        assert_eq!(
            host.identity_files,
            vec![
                text_of(native(home.join(".ssh").join("id"))),
                text_of(native(home.join(".ssh").join("id2"))),
                text_of(native(home.join(".ssh").join("relative_key"))),
            ]
        );
    }

    #[test]
    fn applies_options_before_the_first_host_block_everywhere() {
        let hosts = hosts("IdentityFile ~/.ssh/ed25519\nHost a\n  User ann\n");
        assert_eq!(hosts[0].identity_files.len(), 1);
        assert_eq!(hosts[0].user, "ann");
    }

    #[test]
    fn ignores_match_blocks_but_reports_them() {
        let config = parser("Host a\n  User alice\nMatch host a\n  User mallory\n  Port 2200\n")
            .finish(Path::new("config"));
        assert!(config.match_ignored);
        assert_eq!(
            (config.hosts[0].user.as_str(), config.hosts[0].port),
            ("alice", 22)
        );
    }

    #[test]
    fn inlines_included_files_in_place() {
        let dir = std::env::temp_dir().join(format!("flux-ssh-cfg-{}", Uuid::new_v4()));
        let home = dir.join("me");
        let ssh_dir = home.join(".ssh");
        std::fs::create_dir_all(ssh_dir.join("conf.d")).unwrap();
        std::fs::write(
            ssh_dir.join("config"),
            "Host first\n  User ann\nInclude conf.d/*.conf\nInclude missing.conf\nHost last\n  Port 2201\n",
        )
        .unwrap();
        std::fs::write(
            ssh_dir.join("conf.d").join("b.conf"),
            "Host second\n  User bob\n",
        )
        .unwrap();
        std::fs::write(
            ssh_dir.join("conf.d").join("a.conf"),
            "Host zeroth\n  User zed\n",
        )
        .unwrap();

        let mut parser = Parser::new(ssh_dir, home, "me".to_string());
        let path = parser.ssh_dir.join("config");
        parser.parse_file(&path, 0);
        let config = parser.finish(&path);
        let _ = std::fs::remove_dir_all(&dir);

        // Globbed includes are read in name order, between the surrounding blocks.
        let names: Vec<&str> = config
            .hosts
            .iter()
            .map(|host| host.alias.as_str())
            .collect();
        assert_eq!(names, ["first", "zeroth", "second", "last"]);
        assert!(!config.match_ignored);
    }

    #[test]
    fn a_missing_file_simply_has_no_hosts() {
        let path = std::env::temp_dir().join(format!("flux-ssh-cfg-{}", Uuid::new_v4()));
        let mut parser = Parser::new(path.clone(), path.clone(), "me".to_string());
        parser.parse_file(&path.join("config"), 0);
        assert!(parser.finish(&path).hosts.is_empty());
    }

    // A panic inside an IPC callback aborts the whole app, so blank and
    // comment-only lines (CRLF included) must be skipped, not indexed.
    #[test]
    fn skips_blank_and_comment_lines() {
        let hosts = hosts(
            "\r\n   \r\n# Host not-a-host\n\t# Host another\r\nHost real\n  # Port 2200\n   \n",
        );
        assert_eq!(hosts.len(), 1);
        assert_eq!((hosts[0].alias.as_str(), hosts[0].port), ("real", 22));
    }
}
