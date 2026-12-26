use serde_json::Value;

use crate::error::AppError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    ZhCn,
    EnUs,
}

impl Locale {
    pub fn as_code(self) -> &'static str {
        match self {
            Locale::ZhCn => "zh-CN",
            Locale::EnUs => "en-US",
        }
    }

    pub fn from_code(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed.starts_with("zh") {
            Some(Locale::ZhCn)
        } else if trimmed == "en" || trimmed.starts_with("en-") || trimmed.starts_with("en_") {
            Some(Locale::EnUs)
        } else {
            None
        }
    }
}

/// Platform modifier label matching `MOD_KEY` in `src/i18n/index.ts`.
pub const MOD_KEY: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl+"
};

pub fn detect_system_locale() -> Locale {
    #[cfg(windows)]
    {
        extern "system" {
            fn GetUserDefaultLocaleName(lpLocaleName: *mut u16, cchLocaleName: i32) -> i32;
        }
        let mut buf = [0u16; 85];
        let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if len > 1 {
            let name = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
            if let Some(locale) = Locale::from_code(&name) {
                return locale;
            }
            return Locale::EnUs;
        }
    }

    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            if let Some(locale) = Locale::from_code(&val) {
                return locale;
            }
        }
    }
    Locale::EnUs
}

pub fn resolve_locale(setting: Option<&str>) -> Locale {
    match setting.and_then(Locale::from_code) {
        Some(locale) => locale,
        None => detect_system_locale(),
    }
}

macro_rules! define_messages {
    ($($variant:ident => ($zh:expr, $en:expr),)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Msg {
            $($variant,)+
        }

        pub const ALL_MESSAGES: &[Msg] = &[
            $(Msg::$variant,)+
        ];

        impl Msg {
            pub fn template(self, locale: Locale) -> &'static str {
                match (locale, self) {
                    $((Locale::ZhCn, Msg::$variant) => $zh,)+
                    $((Locale::EnUs, Msg::$variant) => $en,)+
                }
            }
        }
    };
}

define_messages! {
    // Common
    CommonCancel => ("取消", "Cancel"),
    CommonCancelConnect => ("取消连接", "Cancel connection"),
    CommonConnecting => ("正在连接...", "Connecting..."),
    CommonClose => ("关闭", "Close"),
    CommonDelete => ("删除", "Delete"),
    CommonDismiss => ("关闭提示", "Dismiss"),
    CommonSave => ("保存", "Save"),
    CommonSaving => ("保存中...", "Saving…"),

    // Language picker
    LocaleLabel => ("界面语言", "Interface language"),
    LocaleAuto => ("跟随系统", "System default"),
    LocaleZhCn => ("简体中文", "简体中文"),
    LocaleEnUs => ("English", "English"),

    // Sidebar
    SidebarNewProfile => ("新建服务器配置", "New server profile"),
    SidebarQuickConnect => ("快速连接", "Quick connect"),
    SidebarSearchPlaceholder => ("搜索主机或名称...", "Search hosts or names..."),
    SidebarEmpty => ("暂无保存的服务器，点击右上角 + 添加", "No saved servers yet. Click + in the top-right corner to add one"),
    SidebarNoMatch => ("没有匹配的主机", "No matching hosts"),
    SidebarClickToConnect => ("点击连接", "Click to connect"),
    SidebarConnecting => (" · 连接中...", " · Connecting..."),
    SidebarEdit => ("编辑", "Edit"),
    SidebarDelete => ("删除", "Delete"),
    SidebarTagline => ("零侵入 · 纯 SSH/SFTP", "Zero footprint · Pure SSH/SFTP"),
    SidebarKnownHosts => ("管理受信任主机指纹", "Manage trusted host fingerprints"),
    SidebarProjects => ("项目", "Projects"),
    SidebarChatHistory => ("对话记录", "Chats"),
    SidebarCommandLibrary => ("命令仓库", "Command library"),
    SidebarServerLibrary => ("服务器库", "Server library"),
    SidebarNewProject => ("新建项目", "New project"),
    SidebarNoProjects => ("还没有项目", "No projects yet"),
    SidebarProjectServers => ("{count} 台服务器", "{count} servers"),
    SidebarConnectedCount => ("已连接 {count}", "{count} connected"),
    SidebarNoChats => ("还没有对话记录", "No conversations yet"),
    SidebarNewChat => ("新对话", "New chat"),
    SidebarDeleteChat => ("删除对话", "Delete chat"),
    SidebarEditProject => ("编辑项目", "Edit project"),
    SidebarDeleteProject => ("删除项目", "Delete project"),

    // Tab bar & Search
    TabbarHideSidebar => ("收起侧边栏 ({mod}B)", "Hide sidebar ({mod}B)"),
    TabbarShowSidebar => ("展开侧边栏 ({mod}B)", "Show sidebar ({mod}B)"),
    SearchTitle => ("搜索", "Search"),
    SearchTrigger => ("快速搜索 ({mod}K)", "Quick search ({mod}K)"),
    SearchPlaceholder => ("搜索项目、服务器、对话或快捷命令…", "Search projects, servers, conversations, or commands…"),
    SearchEmpty => ("没有匹配的结果", "No matching results"),
    SearchSectionProjects => ("项目", "Projects"),
    SearchSectionServers => ("服务器", "Servers"),
    SearchSectionChats => ("对话", "Conversations"),
    SearchSectionCommands => ("命令仓库", "Commands"),
    SearchHint => ("↑↓ 选择 · Enter 打开 · {mod}K 开关 · Esc 关闭", "↑↓ Navigate · Enter Open · {mod}K Toggle · Esc Close"),
    TabbarCloseTab => ("断开并关闭", "Disconnect and close"),
    TabbarNewConnection => ("新建连接 ({mod}N)", "New connection ({mod}N)"),
    TabbarThemeToLight => ("切换为 Google Chrome 浅色模式", "Switch to the Google Chrome light theme"),
    TabbarThemeToDark => ("切换为 Google Chrome 深色模式", "Switch to the Google Chrome dark theme"),
    TabbarThemeLight => ("浅色", "Light"),
    TabbarThemeDark => ("深色", "Dark"),
    TabbarSftpToggle => ("显示/隐藏 SFTP 文件管理面板 ({mod}E)", "Show/hide the SFTP file panel ({mod}E)"),
    TabbarSftpLabel => ("SFTP 文件", "SFTP files"),
    TabbarSftpUnavailable => ("该服务器未启用 SFTP 子系统", "This server does not provide the SFTP subsystem"),

    // Welcome screen
    WelcomeTagline => (
        "原生性能级 SSH & SFTP 桌面工作台。服务端零安装、零侵入，文件直接由 Rust 引擎流式传输。",
        "A native-speed SSH & SFTP desktop workbench. Nothing to install or leave behind on the server: files stream straight through the Rust engine."
    ),
    WelcomeQuickConnect => ("快速连接服务器", "Quick connect to a server"),
    WelcomeSaveProfile => ("保存服务器配置", "Save a server profile"),
    WelcomeShortcutNew => ("{mod}N 新建连接", "{mod}N New connection"),
    WelcomeShortcutSftp => ("{mod}E 切换 SFTP 面板", "{mod}E Toggle SFTP panel"),
    WelcomeShortcutTofu => ("TOFU 主机指纹校验", "TOFU host key verification"),

    // Connection & Forward config modal
    ConnectTitleQuick => ("快速连接 SSH", "Quick connect SSH"),
    ConnectTitleCreate => ("新建服务器配置", "New server profile"),
    ConnectTitleEdit => ("编辑服务器配置", "Edit server profile"),
    ConnectTitlePrompt => ("连接 {name}", "Connect to {name}"),
    ConnectNameQuick => ("备注名称（可选）", "Label (optional)"),
    ConnectName => ("名称", "Name"),
    ConnectNamePlaceholderQuick => ("例如：阿里云主机（留空自动以 用户名@IP 命名）", "e.g. Cloud host (blank = user@host)"),
    ConnectNamePlaceholder => ("例如：生产环境 Web-01", "e.g. Production Web-01"),
    ConnectSshConfigImport => ("从 ~/.ssh/config 导入", "Import from ~/.ssh/config"),
    ConnectSshConfigPlaceholder => ("选择已有的 Host 配置", "Choose an existing Host entry"),
    ConnectSshConfigSkipped => (
        "该主机用到了 FlintSSH 暂不支持的选项，导入后不会生效：{options}",
        "This host uses options FlintSSH cannot apply, so they will be dropped: {options}"
    ),
    ConnectSshConfigMatchIgnored => ("已忽略 Match 块中的配置", "Options inside Match blocks are ignored"),
    ConnectHost => ("主机地址 (IP / 域名)", "Host (IP / domain)"),
    ConnectHostPlaceholder => ("192.168.1.10 或 example.com", "192.168.1.10 or example.com"),
    ConnectPort => ("端口", "Port"),
    ConnectAiTitle => ("AI 授权", "AI authorization"),
    ConnectAiShare => ("AI 与登录账号共用", "Share the login account with AI"),
    ConnectAiUsername => ("AI 用户名", "AI username"),
    ConnectAiSecret => ("AI 密码", "AI password"),
    ConnectAiSecretPlaceholder => ("AI 账号密码", "AI account password"),
    ConnectAiSecretSaved => ("已保存", "Saved"),
    ConnectAiHint => (
        "关闭共用后，AI 会用独立账号单独建立 SSH 连接，仅支持密码登录。",
        "When sharing is off, AI opens a separate SSH connection with this password-only account."
    ),
    ConnectAiPasswordRequired => (
        "使用独立 AI 账号时请填写 AI 密码（或保留已保存密码）",
        "Enter an AI password (or keep the saved one) when using a dedicated account"
    ),
    ForwardConfigClose => ("关闭表单（不保存）", "Close form without saving"),
    ForwardConfigTitle => ("端口转发配置", "Port forwarding config"),
    ForwardConfigHint => (
        "保存/添加只修改规则列表；最后用底部「仅保存」或「保存并连接」写入服务器配置。启动/停止在会话顶部的「转发」面板。",
        "Save/Add only update this list; use the footer to persist the server profile. Start and stop tunnels from the session Forward panel."
    ),
    ForwardTempTitle => ("临时转发（仅本次会话）", "Temporary forwarding (this session)"),
    ForwardSavedTitle => ("服务器已保存的规则", "Saved on this server"),
    ForwardSavedHint => (
        "来自当前服务器的转发配置，点击启动才会建立隧道。",
        "Forwarding rules from this server profile; start one to open the tunnel."
    ),
    ForwardStartShort => ("启动", "Start"),
    ForwardConfigKind => ("类型", "Type"),
    ForwardConfigAddShort => ("添加", "Add"),
    ForwardConfigAdd => ("添加规则", "Add rule"),
    ForwardConfigSave => ("保存规则", "Save rule"),
    ForwardConfigEdit => ("编辑规则", "Edit rule"),
    ForwardConfigInvalid => ("请填写监听地址和目标地址/端口", "Enter the listen address and target address/port"),
    ConnectUsername => ("用户名", "Username"),
    ConnectAuthType => ("认证方式", "Authentication"),
    ConnectAuthTypePassword => ("密码", "Password"),
    ConnectAuthTypePrivateKey => ("SSH 私钥", "SSH private key"),
    ConnectPrivateKeyPath => ("私钥文件路径", "Private key file"),
    ConnectPrivateKeyPathPlaceholder => ("~/.ssh/id_ed25519", "~/.ssh/id_ed25519"),
    ConnectBrowseKey => ("浏览本地私钥文件", "Browse for a private key file"),
    ConnectPickKeyTitle => ("选择 SSH 私钥文件", "Select SSH private key"),
    ConnectSecretPassword => ("密码", "Password"),
    ConnectSecretPassphrase => ("私钥密码短语（无密码请留空）", "Key passphrase (leave blank if none)"),
    ConnectSecretPlaceholderSaved => ("已加密保存（留空则保持不变）", "Saved encrypted (leave blank to keep)"),
    ConnectSecretPlaceholderPassword => ("输入 SSH 登录密码", "Enter the SSH login password"),
    ConnectSecretPlaceholderPassphrase => ("可选：输入私钥密码短语", "Optional: enter the private key passphrase"),
    ConnectSaveSecretQuick => (
        "保存此服务器并加密记住密码（下次直接点击连接）",
        "Save this server and remember the password encrypted (connect with one click next time)"
    ),
    ConnectSaveSecret => (
        "加密保存密码/密码短语（下次免输入直接连接）",
        "Remember the password/passphrase encrypted (no need to retype it next time)"
    ),
    ConnectSubmitSaveOnly => ("仅保存", "Save only"),
    ConnectSubmitSaveAndConnect => ("保存并连接", "Save and connect"),
    ConnectSubmitConnect => ("连接", "Connect"),

    // Host key & known hosts
    HostKeyTitleChanged => ("警告：主机指纹已变更", "Warning: host key has changed"),
    HostKeyTitleUntrusted => ("验证未知主机指纹", "Verify unknown host key"),
    HostKeyChangedDesc => (
        "服务器 {host} 的公钥指纹与本地记录不一致！这可能是重装系统导致，也可能是中间人攻击（MITM）。如不确定原因，请取消连接。",
        "The public key fingerprint presented by {host} does not match the local record! This may be caused by a system reinstall, but it could also be a man-in-the-middle (MITM) attack. If you are not sure, cancel the connection."
    ),
    HostKeyUntrustedDesc => (
        "首次连接到 {host}。请核对服务器公钥指纹后再继续。",
        "This is the first connection to {host}. Verify the server's public key fingerprint before continuing."
    ),
    HostKeyNewAlgorithm => (
        "该主机已信任其他算法的指纹（{types}），但服务器这次返回了从未记录过的算法的密钥，请格外仔细核对。",
        "Other key algorithms are already trusted for this host ({types}), but the server now presents a key of an algorithm that was never recorded. Verify it with extra care."
    ),
    HostKeyKeyType => ("密钥算法", "Key algorithm"),
    HostKeyExpected => ("本地已信任指纹", "Locally trusted fingerprint"),
    HostKeyCurrentChanged => ("服务器当前返回指纹", "Fingerprint presented by the server"),
    HostKeyCurrentUntrusted => ("服务器指纹 (SHA-256)", "Server fingerprint (SHA-256)"),
    HostKeyCancel => ("取消连接", "Cancel"),
    HostKeyTrustChanged => ("替换并继续连接", "Replace and continue"),
    HostKeyTrustUntrusted => ("信任并连接", "Trust and connect"),
    KnownHostsTitle => ("已信任主机指纹 (TOFU)", "Trusted host fingerprints (TOFU)"),
    KnownHostsEmpty => ("暂无已信任主机记录", "No trusted hosts yet"),
    KnownHostsRemove => ("移除信任记录", "Remove trusted fingerprint"),

    // Terminal
    TerminalTabTitle => ("终端 {n}", "Terminal {n}"),
    TerminalNewTab => ("新建终端标签页", "New terminal tab"),
    TerminalCloseTab => ("关闭终端", "Close terminal"),
    TerminalFontSmaller => ("减小字体", "Decrease font size"),
    TerminalFontLarger => ("增大字体", "Increase font size"),
    TerminalClear => ("清空当前终端屏幕", "Clear the terminal screen"),
    TerminalAiTab => ("AI 终端", "AI Terminal"),
    TerminalAiEmpty => (
        "AI 在此服务器上执行的命令与实时输出会显示在这里",
        "Commands and live output run by the AI on this server appear here"
    ),
    TerminalAiReadonly => ("只读实时日志", "Read-only live log"),
    TerminalAiClear => ("清空 AI 终端", "Clear AI terminal"),
    TerminalCopy => ("复制", "Copy"),
    TerminalCopied => ("已复制", "Copied"),
    TerminalSendToAi => ("发给 AI", "Send to AI"),
    TerminalReconnect => ("重新连接", "Reconnect"),
    TerminalReconnecting => ("正在重连…", "Reconnecting…"),
    TerminalReconnectNoProfile => (
        "该会话没有保存的服务器配置，请从服务器库重新连接",
        "This session has no saved server profile; reconnect it from the server library"
    ),
    TerminalRenameHint => ("双击修改备注", "Double-click to rename"),
    TerminalRenamePlaceholder => ("给终端起个名字", "Name this terminal"),
    TerminalCompleteTitle => ("命令补全", "Commands"),
    TerminalCompleteCount => ("{count} 个命令", "{count} commands"),
    TerminalCompleteCustom => ("自定义", "Custom"),
    TerminalCompleteRecent => ("最近", "Recent"),
    TerminalCompleteHint => ("Tab 补全 · ↑↓ 选择 · Esc 关闭", "Tab complete · ↑↓ select · Esc close"),
    TerminalDisconnected => ("终端已断开: {reason}", "Terminal disconnected: {reason}"),
    TerminalCloseReasonRemoteClosed => ("远程会话已关闭", "The remote session was closed"),
    TerminalCloseReasonWriteFailed => ("写入失败: {cause}", "Write error: {cause}"),
    TerminalCloseReasonUnknown => ("未知原因", "Unknown reason"),

    // Transfer bar
    TransfersTitle => ("传输队列", "Transfers"),
    TransfersInProgress => ("{count} 个进行中", "{count} in progress"),
    TransfersTotal => ("共 {count} 项", "{count} total"),
    TransfersClearFinished => ("清除已完成", "Clear finished"),
    TransfersCancel => ("取消传输", "Cancel transfer"),
    TransfersCompleted => ("已完成 ({size})", "Done ({size})"),
    TransfersCancelled => ("已取消", "Cancelled"),
    TransfersFailed => ("失败: {error}", "Failed: {error}"),

    // SFTP pane
    SftpUploadTitle => ("上传到 {path}", "Upload to {path}"),
    SftpSaveTitle => ("保存 {name}", "Save {name}"),
    SftpGoUp => ("返回上级目录", "Go to parent folder"),
    SftpGoHome => ("主目录", "Home folder"),
    SftpRefresh => ("刷新", "Refresh"),
    SftpUploadButton => ("上传文件", "Upload files"),
    SftpUploadTo => ("上传文件到 {path}", "Upload files to {path}"),
    SftpMkdir => ("新建目录", "New folder"),
    SftpShowTree => ("显示左侧目录树", "Show folder tree"),
    SftpHideTree => ("隐藏左侧目录树", "Hide folder tree"),
    SftpShowHidden => ("显示隐藏文件", "Show hidden files"),
    SftpHideHidden => ("隐藏点文件", "Hide hidden files"),
    SftpColName => ("名称", "Name"),
    SftpColSize => ("大小", "Size"),
    SftpColPermissions => ("权限", "Permissions"),
    SftpColModified => ("修改时间", "Modified"),
    SftpColActions => ("操作", "Actions"),
    SftpLoading => ("正在读取目录...", "Loading folder..."),
    SftpEmpty => ("目录为空", "This folder is empty"),
    SftpOpenFolder => ("双击进入目录", "Double-click to open"),
    SftpDownloadHint => ("双击编辑文件", "Double-click to edit"),
    SftpEdit => ("编辑", "Edit"),
    SftpNewFile => ("新建文件", "New file"),
    SftpNewFileTitle => ("新建文件", "New file"),
    SftpNewFileDescription => ("将在 {path} 下创建空文件并打开编辑", "An empty file will be created under {path} and opened in the editor"),
    SftpNewFileNameLabel => ("文件名称", "File name"),
    SftpNewFileConfirm => ("创建并编辑", "Create & Edit"),
    SftpDownload => ("下载", "Download"),
    SftpRename => ("重命名", "Rename"),
    EditorLoading => ("正在读取文件内容…", "Loading file content…"),
    EditorSaving => ("保存中…", "Saving…"),
    EditorSavedToast => ("已保存 {name}", "Saved {name}"),
    EditorModifiedBadge => ("未保存", "Modified"),
    EditorWordWrap => ("自动换行", "Word wrap"),
    EditorReload => ("重新加载", "Reload"),
    EditorFind => ("查找", "Find"),
    EditorFindPlaceholder => ("在文件中查找…", "Find in file…"),
    EditorFindNoMatches => ("无匹配", "0 / 0"),
    EditorLossyWarning => (
        "该文件包含非 UTF-8 字节，已按替换字符显示；保存后将以 UTF-8 编码写入。",
        "This file contains non-UTF-8 bytes; saving will re-encode it as UTF-8."
    ),
    EditorStats => ("{lines} 行 · {size}", "{lines} lines · {size}"),
    EditorShortcutHint => ("{mod}S 保存 · {mod}F 查找 · Esc 关闭", "{mod}S Save · {mod}F Find · Esc Close"),
    EditorMenuUndo => ("撤销", "Undo"),
    EditorMenuRedo => ("重做", "Redo"),
    EditorMenuCut => ("剪切", "Cut"),
    EditorMenuCopy => ("复制", "Copy"),
    EditorMenuPaste => ("粘贴", "Paste"),
    EditorMenuSelectAll => ("全选", "Select All"),
    EditorDiscardTitle => ("放弃未保存的修改？", "Discard unsaved changes?"),
    EditorDiscardDescription => (
        "文件 {name} 有未保存的更改，继续操作将丢失这些修改。",
        "{name} has unsaved changes. Continuing will discard your edits."
    ),
    EditorDiscardConfirm => ("放弃修改", "Discard"),
    SftpSymlink => ("符号链接", "Symbolic link"),
    SftpMkdirTitle => ("新建远程目录", "New remote folder"),
    SftpMkdirDescription => ("将在 {path} 下创建目录", "A folder will be created under {path}"),
    SftpMkdirNameLabel => ("目录名称", "Folder name"),
    SftpMkdirConfirm => ("创建", "Create"),
    SftpRenameDescription => ("原名称: {name}", "Current name: {name}"),
    SftpRenameNameLabel => ("新名称", "New name"),
    SftpRenameConfirm => ("确定", "OK"),
    SftpDeleteDirTitle => ("删除目录", "Delete folder"),
    SftpDeleteFileTitle => ("删除文件", "Delete file"),
    SftpDeleteDescription => ("确认删除 {path}？{note}", "Delete {path}?{note}"),
    SftpDeleteDirNote => ("（仅支持删除空目录）", " (only empty folders can be deleted)"),
    SftpDeleteFileNote => ("此操作不可撤销。", " This cannot be undone."),
    SftpOverwriteTitle => ("覆盖远程文件？", "Overwrite remote file?"),
    SftpOverwriteDescription => (
        "远程已存在 {name}，继续将覆盖该文件。",
        "{name} already exists on the remote host. Continuing will overwrite it."
    ),
    SftpOverwriteConfirm => ("覆盖", "Overwrite"),

    // Folder tree
    TreeTitle => ("目录", "Folders"),
    TreeRoot => ("根目录 /", "Root /"),
    TreeHome => ("主目录 ({path})", "Home ({path})"),
    TreeShowHidden => ("显示隐藏目录", "Show hidden folders"),
    TreeHideHidden => ("隐藏点目录", "Hide hidden folders"),
    TreeRefresh => ("刷新目录树", "Refresh tree"),
    TreeCollapse => ("折叠目录", "Collapse folder"),
    TreeExpand => ("展开目录", "Expand folder"),
    TreeCd => ("在终端 cd 到 {path}", "cd to {path} in the terminal"),
    TreeLoadFailed => ("加载失败", "Failed to load"),

    // Profile deletion
    ProfileDeleteTitle => ("删除服务器配置", "Delete server profile"),
    ProfileDeleteDescription => (
        "确定删除 \"{name}\" ({host}) 吗？如果保存了凭据，也会一并清除。",
        "Delete \"{name}\" ({host})? Any saved credentials will be removed as well."
    ),

    // Port forward
    ForwardLabel => ("端口转发", "Port forwarding"),
    ForwardTitle => ("端口转发", "Port forwarding"),
    ForwardSubtitle => ("通过当前 SSH 会话建立隧道", "Create a tunnel over this SSH session"),
    ForwardKindLocal => ("本地转发", "Local"),
    ForwardKindRemote => ("远程转发", "Remote"),
    ForwardKindDynamic => ("动态 SOCKS5", "SOCKS5"),
    ForwardKindLocalDesc => ("本机监听 → 经服务器访问目标（-L）", "Listen locally, reach the target through the server (-L)"),
    ForwardKindRemoteDesc => ("服务器监听 → 转回本机目标（-R）", "Listen on the server, forward back to a local target (-R)"),
    ForwardKindDynamicDesc => ("本机 SOCKS5 代理 → 经服务器出网（-D）", "Local SOCKS5 proxy over the SSH connection (-D)"),
    ForwardBind => ("监听地址", "Listen address"),
    ForwardTarget => ("目标地址", "Target address"),
    ForwardHost => ("主机", "Host"),
    ForwardPort => ("端口", "Port"),
    ForwardStart => ("启动转发", "Start forwarding"),
    ForwardStop => ("停止", "Stop"),
    ForwardRunning => ("运行中", "Running"),
    ForwardEmpty => ("当前会话还没有转发规则", "No forwarding rules for this session yet"),
    ForwardBindHint => ("默认只监听 127.0.0.1；填 0.0.0.0 会暴露到局域网", "127.0.0.1 only by default; 0.0.0.0 exposes the port to your network"),
    ForwardRemoteHint => ("远程转发需要服务器允许 AllowTcpForwarding", "Remote forwarding requires AllowTcpForwarding on the server"),
    ForwardInvalidPort => ("端口需在 0–65535 之间", "Ports must be between 0 and 65535"),
    ForwardInvalidTarget => ("请填写目标主机和端口", "Enter a target host and port"),
    ForwardInvalidBind => ("请填写监听地址和端口", "Enter a listen address and port"),

    // Command library
    CommandLibraryTitle => ("命令仓库", "Command library"),
    CommandLibraryHint => (
        "自定义命令会优先出现在终端补全中；别名和命令首个单词都能触发。",
        "Saved commands rank first in terminal completion; match by alias or by the first word."
    ),
    CommandLibrarySearch => ("搜索别名或命令", "Search alias or command"),
    CommandLibraryEmpty => ("还没有自定义命令，点击右上角新建", "No saved commands yet. Create one from the button above"),
    CommandLibraryAdd => ("新建命令", "New command"),
    CommandLibraryGeneral => ("通用", "General"),
    CommandLibraryServer => ("指定服务器", "Server-specific"),
    CommandLibraryNewTitle => ("新建自定义命令", "New custom command"),
    CommandLibraryEditTitle => ("编辑自定义命令", "Edit custom command"),
    CommandLibraryAlias => ("别名（可选）", "Alias (optional)"),
    CommandLibraryAliasPlaceholder => ("例如：nginx-error", "e.g. nginx-error"),
    CommandLibraryAliasHint => ("别名只用于联想，不填则按命令首个单词联想", "The alias is only used for completion; leave it empty to match the first word"),
    CommandLibraryCommand => ("命令", "Command"),
    CommandLibraryCommandPlaceholder => ("例如：tail -f /www/server/nginx/logs/error.log", "e.g. tail -f /www/server/nginx/logs/error.log"),
    CommandLibraryCommandHint => ("单行 shell 命令，选中后直接插入终端", "A single-line shell command inserted into the terminal"),
    CommandLibraryScope => ("适用范围", "Scope"),
    CommandLibraryScopeGlobal => ("通用（所有服务器）", "General (all servers)"),
    CommandLibraryScopeServer => ("指定服务器", "Specific servers"),
    CommandLibraryServers => ("选择服务器", "Select servers"),
    CommandLibraryServersRequired => ("请至少选择一台服务器", "Select at least one server"),
    CommandLibraryDeleteTitle => ("删除自定义命令", "Delete custom command"),
    CommandLibraryDeleteDescription => ("确定删除「{name}」吗？", "Delete \"{name}\"?"),
    CommandLibraryCount => ("{count} 条", "{count} saved"),

    // Projects & Server Library
    ProjectTitleCreate => ("新建项目", "New project"),
    ProjectTitleEdit => ("编辑项目", "Edit project"),
    ProjectName => ("项目名称", "Project name"),
    ProjectNamePlaceholder => ("例如：电商生产环境", "e.g. Storefront production"),
    ProjectServers => ("项目服务器", "Project servers"),
    ProjectSelectAll => ("全选", "Select all"),
    ProjectClearAll => ("清空", "Clear"),
    ProjectConnectFailed => ("这些服务器需要手动连接：{names}", "These servers need a manual connection: {names}"),
    ProjectServersHint => ("一个项目可以包含多台服务器（多机部署时一起管理）", "A project can include several servers (multi-host deployments)"),
    ProjectNoServers => ("这个项目还没有服务器", "This project has no servers yet"),
    ProjectAddServers => ("添加服务器", "Add servers"),
    ProjectManageServers => ("管理项目服务器", "Manage project servers"),
    ProjectOpenLibrary => ("打开服务器库", "Open server library"),
    ProjectEmptyTitle => ("创建项目开始", "Create a project to begin"),
    ProjectEmptyHint => ("项目可以包含多台服务器；AI 对话、终端和文件都围绕项目工作。", "Projects group servers; the AI chat, terminal and files all work inside a project."),
    ProjectEmptyNew => ("新建项目", "New project"),
    ProjectDeleteTitle => ("删除项目", "Delete project"),
    ProjectDeleteDescription => (
        "确定删除项目「{name}」吗？该项目的对话记录也会一起删除。",
        "Delete \"{name}\"? Its conversations will be removed as well."
    ),
    ProjectConnectAll => ("连接全部服务器", "Connect all servers"),
    ProjectConnect => ("连接", "Connect"),
    ProjectConnecting => ("连接中…", "Connecting…"),
    ProjectServersEmpty => ("项目里还没有服务器，先去服务器库添加并勾选。", "No servers yet. Add and select them from the server library first."),
    ChatDeleteTitle => ("删除对话", "Delete conversation"),
    ChatDeleteDescription => ("确定删除对话「{name}」吗？", "Delete \"{name}\"?"),
    ServerLibraryTitle => ("服务器库", "Server library"),
    ServerLibraryAiAccount => ("AI: {name}", "AI: {name}"),
    ServerLibraryForwards => ("{count} 条转发", "{count} forwards"),
    ServerLibraryHint => ("连接过的服务器会收藏在这里，侧栏只显示项目。", "Connected servers are collected here; the sidebar only shows projects."),
    ServerLibraryAdd => ("新建服务器", "New server"),
    ServerLibraryEmpty => ("服务器库还是空的，先添加一台服务器", "The library is empty. Add a server first"),
    ServerLibrarySearch => ("搜索服务器", "Search servers"),
    ServerLibraryConnected => ("已连接", "Connected"),
    ServerLibraryExport => ("导出", "Export"),
    ServerLibraryImport => ("导入", "Import"),
    WorkspaceSelectServer => ("选择服务器", "Select server"),
    WorkspaceNone => ("仅聊天", "Chat only"),
    AiEmptyProjectTitle => ("在「{name}」里做什么？", "What should we do in \"{name}\"?"),
    AiEmptyProjectHint => ("可以直接问我；选择项目里的服务器后，我就能在上面执行命令。", "Ask me anything. Pick a server from this project and I can run commands there."),
    AiToolTarget => ("目标", "Target"),
    AiToolNoTarget => ("未选择服务器", "No server selected"),
    AiToolNeedTarget => ("请先选择目标服务器", "Select a target server first"),
    FilesTitle => ("文件", "Files"),
    FilesCollapse => ("收起文件面板", "Collapse the file panel"),
    FilesExpand => ("展开文件面板", "Expand the file panel"),
    FilesUnavailable => ("该服务器没有 SFTP 子系统", "This server has no SFTP subsystem"),
    TerminalConnectTitle => ("连接项目服务器", "Connect project servers"),
    TerminalConnectHint => ("点击服务器建立会话，或一次性连接全部。", "Click a server to open a session, or connect all at once."),
    TerminalConnectAll => ("全部连接", "Connect all"),
    TerminalNoServers => ("这个项目还没有服务器，先在项目设置里添加。", "This project has no servers yet. Add them in the project settings."),
    TerminalConnectingServer => ("连接中…", "Connecting…"),

    // AI Assistant
    AiTitle => ("AI 助手", "AI assistant"),
    AiModel => ("模型", "Model"),
    AiPermissionLabel => ("命令执行权限", "Command permission"),
    AiPermissionConfirm => ("逐条确认", "Ask each time"),
    AiPermissionSmart => ("只读自动", "Read-only auto"),
    AiPermissionAuto => ("全部自动", "Run everything"),
    AiPermissionConfirmDesc => ("每条命令都需要你点“运行”", "Every command waits for your approval"),
    AiPermissionSmartDesc => ("只读排查命令自动执行，写操作仍需确认（推荐）", "Read-only checks run automatically; writes still ask (recommended)"),
    AiPermissionAutoDesc => ("所有命令直接执行，仅建议在完全信任的服务器上使用", "Every command runs immediately; use only on servers you fully trust"),
    AiPermissionSmartNotice => ("只读命令会自动执行，写入、删除、重启等操作仍会先询问你", "Read-only commands run automatically; writes, deletes and restarts still ask first"),
    AiPermissionAutoNotice => ("全部命令都会自动执行，请确认这台服务器可以承受误操作", "Every command runs automatically. Make sure this server can tolerate mistakes"),
    AiToolAuto => ("自动", "Auto"),
    AiSettings => ("AI 设置", "AI settings"),
    AiNewChat => ("新对话", "New chat"),
    AiCollapse => ("收起对话面板", "Collapse the chat panel"),
    AiExpand => ("展开对话面板", "Expand the chat panel"),
    AiSuggestionDisk => ("看看磁盘和内存占用", "Check disk and memory usage"),
    AiSuggestionLogs => ("排查最近的系统错误日志", "Investigate recent system error logs"),
    AiSuggestionService => ("检查 nginx 服务状态", "Check the nginx service status"),
    AiPlaceholder => ("描述你要做的事，Enter 发送，Shift+Enter 换行", "Describe what you need. Enter sends, Shift+Enter adds a line"),
    AiSend => ("发送", "Send"),
    AiStop => ("停止", "Stop"),
    AiThinking => ("正在思考…", "Thinking…"),
    AiNotConfigured => ("还没有配置 AI，请先填写 API Key 和模型", "The AI is not configured yet. Add an API key and model first"),
    AiConfigure => ("去配置", "Configure"),
    AiYou => ("你", "You"),
    AiAssistant => ("AI", "AI"),
    AiToolPending => ("等待确认", "Waiting for approval"),
    AiToolRunning => ("执行中…", "Running…"),
    AiToolOk => ("已完成", "Completed"),
    AiToolFailed => ("执行失败", "Failed"),
    AiToolRejected => ("已拒绝", "Rejected"),
    AiToolRun => ("运行", "Run"),
    AiToolReject => ("拒绝", "Reject"),
    AiToolDanger => ("高风险命令", "Risky command"),
    AiToolExit => ("退出码 {code}", "Exit code {code}"),
    AiToolTruncated => ("输出已截断", "Output truncated"),
    AiToolTimedOut => ("执行超时，已终止", "Timed out and terminated"),
    AiToolStdout => ("输出", "Output"),
    AiToolStderr => ("错误输出", "Error output"),
    AiStopped => ("已停止生成", "Generation stopped"),
    AiRequestFailed => ("请求失败", "Request failed"),

    // AI Provider presets & Settings
    AiSettingsTitle => ("AI 服务配置", "AI provider settings"),
    AiSettingsProvider => ("服务商", "Provider"),
    AiSettingsPresetDeepseek => ("DeepSeek", "DeepSeek"),
    AiSettingsPresetOpenai => ("OpenAI", "OpenAI"),
    AiSettingsPresetGemini => ("Google Gemini", "Google Gemini"),
    AiSettingsPresetOpenrouter => ("OpenRouter", "OpenRouter"),
    AiSettingsPresetSiliconflow => ("硅基流动 SiliconFlow", "SiliconFlow"),
    AiSettingsPresetDashscope => ("阿里云百炼 (Qwen)", "Alibaba Bailian (Qwen)"),
    AiSettingsPresetVolcengine => ("火山引擎方舟 (豆包)", "Volcengine Ark (Doubao)"),
    AiSettingsPresetZhipu => ("智谱 AI (GLM)", "Zhipu AI (GLM)"),
    AiSettingsPresetMoonshot => ("月之暗面 (Kimi)", "Moonshot (Kimi)"),
    AiSettingsPresetMinimax => ("MiniMax", "MiniMax"),
    AiSettingsPresetXai => ("xAI (Grok)", "xAI (Grok)"),
    AiSettingsPresetGroq => ("Groq", "Groq"),
    AiSettingsPresetOllama => ("本地 Ollama", "Local Ollama"),
    AiSettingsPresetLmstudio => ("本地 LM Studio", "Local LM Studio"),
    AiSettingsPresetCustom => ("自定义 (OpenAI 兼容)", "Custom (OpenAI Compatible)"),
    AiSettingsSearchProviders => ("搜索服务商…", "Search providers…"),
    AiSettingsNoProviders => ("未找到匹配的服务商", "No matching providers"),
    AiSettingsActive => ("当前启用", "Active"),
    AiSettingsLocalTag => ("本地服务", "Local"),
    AiSettingsCompatTag => ("OpenAI 兼容", "OpenAI Compatible"),
    AiSettingsResetUrl => ("恢复默认", "Reset"),
    AiSettingsShowKey => ("显示 Key", "Show key"),
    AiSettingsHideKey => ("隐藏 Key", "Hide key"),
    AiSettingsPresetModels => ("常用模型", "Recommended models"),
    AiSettingsFetchedModels => ("已获取模型（{count}）", "Fetched models ({count})"),
    AiSettingsFilterModels => ("筛选模型…", "Filter models…"),
    AiSettingsSaveAndUse => ("保存并启用", "Save & Enable"),
    AiSettingsSaveOnly => ("仅保存", "Save"),
    AiSettingsConfigured => ("已配置", "Configured"),
    AiSettingsSavedHint => ("已保存当前服务商配置", "Provider configuration saved"),
    AiModelSwitch => ("切换模型", "Switch model"),
    AiModelManage => ("管理模型服务…", "Manage AI providers…"),
    AiModelNoConfigured => ("暂无已配置的服务商", "No configured providers yet"),
    AiSettingsBaseUrl => ("API Base URL", "API base URL"),
    AiSettingsBaseUrlPlaceholder => ("https://api.deepseek.com/v1", "https://api.deepseek.com/v1"),
    AiSettingsBaseUrlHint => (
        "兼容 OpenAI 的接口，程序会请求 {base}/chat/completions 和 {base}/models",
        "Any OpenAI-compatible endpoint. Requests go to {base}/chat/completions and {base}/models"
    ),
    AiSettingsBaseUrlInvalid => ("API 地址必须以 http:// 或 https:// 开头", "The API base URL must start with http:// or https://"),
    AiSettingsModelRequired => ("请填写或选择模型名称", "Enter or choose a model name"),
    AiSettingsApiKey => ("API Key", "API key"),
    AiSettingsApiKeyPlaceholder => ("粘贴你的 API Key", "Paste your API key"),
    AiSettingsApiKeySaved => ("已加密保存（留空保持不变）", "Saved encrypted (leave empty to keep it)"),
    AiSettingsApiKeyOptionalLocal => ("本地模型服务通常不需要 API Key，可以留空", "Local model servers usually need no API key; leave this empty"),
    AiSettingsModel => ("模型", "Model"),
    AiSettingsModelPlaceholder => ("例如 deepseek-chat", "e.g. deepseek-chat"),
    AiSettingsModelHint => ("可手动填写模型名，或点击右侧按钮从服务端获取", "Type a model name, or fetch the list from the server"),
    AiSettingsFetch => ("获取模型列表", "Fetch models"),
    AiSettingsFetching => ("获取中…", "Fetching…"),
    AiSettingsClearKey => ("删除已保存的 Key", "Delete the saved key"),
    AiSettingsSecurity => (
        "API Key 使用 AES-256-GCM 加密保存在本机，只由 Rust 后端直接发送给模型服务，不会出现在前端存储或配置文件中。",
        "The API key is encrypted with AES-256-GCM on this machine. Only the Rust backend sends it to the model service; it never appears in frontend storage or config files."
    ),
    AiSettingsKeyRequired => ("请填写 API Key", "Enter an API key"),

    // Settings Modal
    SettingsTitle => ("设置", "Settings"),
    SettingsTabGeneral => ("通用", "General"),
    SettingsTabTerminal => ("终端", "Terminal"),
    SettingsTabAi => ("AI 模型服务", "AI Providers"),
    SettingsTabSecurity => ("安全与主机", "Security & Hosts"),
    SettingsTerminalPreviewRemote => ("远程服务器", "Remote server"),
    SettingsTerminalPreviewLocal => ("本机", "Local Machine"),
    SettingsTerminalFont => ("字体与字号", "Font & size"),
    SettingsTerminalFontDesc => (
        "设置终端等宽字体和默认字号，也可在终端工具栏随时微调",
        "Choose the monospace font and default size (still adjustable in the toolbar)"
    ),
    SettingsTerminalFontJetbrains => ("JetBrains Mono（内置）", "JetBrains Mono (Bundled)"),
    SettingsTerminalFontSfMono => ("SF Mono", "SF Mono"),
    SettingsTerminalFontFiraCode => ("Fira Code", "Fira Code"),
    SettingsTerminalFontCascadia => ("Cascadia Code", "Cascadia Code"),
    SettingsTerminalFontSystem => ("系统默认等宽", "System Monospace"),
    SettingsTerminalScheme => ("终端配色", "Color scheme"),
    SettingsTerminalSchemeDesc => ("选择终端画布与 ANSI 配色，默认跟随界面主题", "Terminal canvas and ANSI palette; defaults to following app theme"),
    SettingsTerminalSchemeFollow => ("跟随界面主题", "Follow app theme"),
    SettingsTerminalSchemeNative => ("跟随本机终端样式", "Follow native terminal"),
    SettingsTerminalSchemeAntigravityDark => ("Flint 石墨深色", "Flint Graphite Dark"),
    SettingsTerminalSchemeAntigravityLight => ("Flint 浅色", "Flint Light"),
    SettingsTerminalSchemeTokyoNight => ("Tokyo Night", "Tokyo Night"),
    SettingsTerminalSchemeOneDark => ("One Dark", "One Dark"),
    SettingsTerminalSchemeCatppuccinMocha => ("Catppuccin Mocha", "Catppuccin Mocha"),
    SettingsTerminalSchemeGithubLight => ("GitHub 浅色", "GitHub Light"),
    SettingsTerminalCursor => ("光标与交互", "Cursor & behavior"),
    SettingsTerminalCursorDesc => ("配置光标样式、闪烁以及命令自动补全提示", "Configure cursor style, blinking, and command completion popup"),
    SettingsTerminalCursorBar => ("竖线", "Bar"),
    SettingsTerminalCursorBlock => ("方块", "Block"),
    SettingsTerminalCursorUnderline => ("下划线", "Underline"),
    SettingsTerminalCursorBlink => ("光标闪烁", "Cursor blink"),
    SettingsTerminalCompletion => ("终端命令补全弹窗", "Command completion popup"),
    SettingsTerminalLocal => ("本机终端", "Local terminal"),
    SettingsTerminalLocalDesc => (
        "选择内置「本机」终端沿用通用设置，还是使用本机终端原生样式",
        "Choose whether the built-in Local Machine terminal follows global settings or uses the native terminal style"
    ),
    SettingsTerminalLocalFollow => ("跟随通用设置", "Follow terminal settings"),
    SettingsTerminalLocalNative => ("使用本机终端样式", "Use native terminal style"),
    SettingsTerminalLocalNativeHint => (
        "使用系统等宽字体、方块光标与经典系统终端配色，并关闭内置补全弹窗以保留本机 Shell 原生体验",
        "Uses system monospace font, block cursor, classic native terminal palette, and disables the built-in completion popup"
    ),
    SettingsGeneralAppearance => ("外观主题", "Appearance"),
    SettingsGeneralAppearanceDesc => ("选择应用界面的外观主题，可跟随系统自动切换", "Choose light, dark, or follow system appearance"),
    SettingsGeneralThemeSystem => ("跟随系统", "System"),
    SettingsGeneralThemeLight => ("浅色", "Light"),
    SettingsGeneralThemeDark => ("深色", "Dark"),
    SettingsGeneralLanguage => ("界面语言", "Language"),
    SettingsGeneralLanguageDesc => ("切换应用显示语言，可跟随系统自动选择", "Switch display language or follow system locale"),
    SettingsGeneralBackup => ("备份与迁移", "Backup & migration"),
    SettingsGeneralBackupDesc => (
        "导出或导入完整配置（服务器、项目、命令仓库、主机指纹、应用与 AI 设置）",
        "Export or import your full configuration (servers, projects, commands, known hosts, app & AI settings)"
    ),
    SettingsGeneralBackupExport => ("导出完整备份", "Export backup"),
    SettingsGeneralBackupImport => ("导入备份", "Import backup"),
    SettingsGeneralUpdate => ("软件更新", "Software update"),
    SettingsGeneralUpdateDesc => ("检查 GitHub Releases 最新版本，支持在应用内直接下载并安装更新", "Check GitHub Releases for new versions and download & install updates directly in-app"),
    SettingsGeneralAutoUpdate => ("启动时自动检查新版本", "Automatically check for updates on startup"),
    UpdateBadgeAvailable => ("v{version} 可更新", "v{version} available"),
    UpdateBadgeDownloading => ("更新 {pct}%", "Updating {pct}%"),
    UpdateBadgeReady => ("安装并重启", "Install & restart"),
    UpdateCurrentVersion => ("当前版本 v{version}", "Current version v{version}"),
    UpdateCheckNow => ("检查更新", "Check for updates"),
    UpdateChecking => ("正在检查…", "Checking…"),
    UpdateUpToDate => ("当前已是最新版本（v{version}）", "You're up to date (v{version})"),
    UpdateViewDetails => ("查看新版本 v{version}", "View update v{version}"),
    UpdateModalTitle => ("发现新版本 v{version}", "Update available: v{version}"),
    UpdateModalNotesLabel => ("更新说明", "Release notes"),
    UpdateModalNotesEmpty => ("该版本暂无详细更新说明。", "No release notes provided for this version."),
    UpdateDownloadNow => ("下载并安装", "Download & install"),
    UpdateDownloadingStatus => ("正在下载更新… {downloaded} / {total} ({pct}%)", "Downloading update… {downloaded} / {total} ({pct}%)"),
    UpdateReadyStatus => ("新版本已下载并校验完成，点击立即安装并重启即可生效。", "Update downloaded and verified. Install and restart FlintSSH to apply."),
    UpdateReadyToast => ("FlintSSH v{version} 已准备就绪，点击顶栏「安装并重启」即可更新", "FlintSSH v{version} is ready. Click 'Install & restart' in the top bar"),
    UpdateRestartNow => ("立即安装并重启", "Install & restart"),
    UpdateRunInBackground => ("后台下载", "Hide"),
    UpdateCancelDownload => ("取消下载", "Cancel download"),
    UpdateOpenReleasePage => ("前往发布页", "Release page"),
    UpdateLater => ("稍后", "Later"),
    SettingsSecurityDesc => (
        "SSH 首次连接时记录的服务器公钥指纹，移除后下次连接将重新校验",
        "Trusted SSH host key fingerprints recorded on first connection"
    ),
    LocalServerName => ("本机", "Local Machine"),
    LocalServerTag => ("本机", "Local"),

    // Errors
    ErrorHostKeyUntrusted => ("主机 {host}:{port} 的指纹未经信任", "The host key of {host}:{port} is not trusted yet"),
    ErrorHostKeyChanged => ("主机 {host}:{port} 的指纹已变更", "The host key of {host}:{port} has changed"),
    ErrorAuthPasswordRequired => ("请输入登录密码", "A password is required"),
    ErrorAuthNoSavedPassword => ("没有已保存的密码，请重新输入", "No saved password found. Please enter it again"),
    ErrorAuthInvalidCredentials => ("用户名或密码错误", "Invalid username or password"),
    ErrorAuthPrivateKeyPathRequired => ("请填写私钥文件路径", "The private key file is required"),
    ErrorAuthPrivateKeyLoadFailed => ("私钥加载失败：{cause}", "Failed to load the private key: {cause}"),
    ErrorAuthPublicKeyRejected => ("服务器拒绝了公钥认证", "The server rejected public key authentication"),
    ErrorAuthGeneric => ("认证失败", "Authentication failed"),
    ErrorConnectTimeout => ("连接 {host}:{port} 超时（{seconds} 秒），请检查地址、端口和网络", "Timed out connecting to {host}:{port} after {seconds}s. Check the address, port and network"),
    ErrorFileExists => ("远程已存在同名文件：{path}", "A file with this name already exists on the remote host: {path}"),
    ErrorSftpUnavailable => ("该服务器未启用 SFTP 子系统", "This server does not provide the SFTP subsystem"),
    ErrorIsDirectory => ("无法直接作为文件打开目录：{name}", "Cannot open or upload a folder as a file: {name}"),
    ErrorFileTooLargeToEdit => (
        "文件过大（{size}），内置编辑器最大支持 {max}，请下载到本地后查看",
        "File is too large ({size}); the built-in editor supports up to {max}. Download it locally instead"
    ),
    ErrorBinaryFileNotEditable => (
        "无法直接编辑二进制文件：{name}",
        "Binary file cannot be edited as text: {name}"
    ),
    ErrorTransferCancelled => ("传输已取消", "Transfer cancelled"),
    ErrorSessionNotFound => ("会话已失效，请重新连接", "The session is no longer available. Please reconnect"),
    ErrorPathInvalidFilename => ("文件或文件夹名称无效：'{name}'", "Invalid file or folder name: '{name}'"),
    ErrorPathEmptyOrNul => ("路径不能为空或包含 NUL 字符", "The path cannot be empty or contain NUL bytes"),
    ErrorPathInvalidLocalFilename => ("本地文件名无效", "Invalid local filename"),
    ErrorPathDeleteRootRefused => ("拒绝删除根目录", "Refusing to delete the root folder"),
    ErrorInvalidInput => ("输入无效：{cause}", "Invalid input: {cause}"),
    ErrorKeychain => ("钥匙串/密钥库错误：{cause}", "Keychain error: {cause}"),
    ErrorIo => ("本地 I/O 错误：{cause}", "Local I/O error: {cause}"),
    ErrorSsh => ("SSH 错误：{cause}", "SSH error: {cause}"),
    ErrorSftp => ("SFTP 错误：{cause}", "SFTP error: {cause}"),
    ErrorAi => ("AI 请求失败：{cause}", "AI request failed: {cause}"),
    ErrorAiCancelled => ("已停止", "Stopped"),
    ErrorBackupInvalidFormat => ("备份文件格式无效，请选择 FlintSSH 导出的 JSON 备份", "Invalid backup file format. Choose a FlintSSH JSON backup."),
    ErrorBackupUnsupportedVersion => ("不支持的备份文件版本（v{version}）", "Unsupported backup format version (v{version})"),
    ErrorBackupPassphraseRequired => ("该备份包含加密凭据，请输入口令", "This backup contains encrypted credentials; enter the passphrase"),
    ErrorBackupWrongPassphrase => ("解密码口令错误或加密内容已损坏", "Incorrect passphrase or corrupted encrypted data"),
    ErrorBackupInvalidData => ("备份数据无效：{cause}", "Invalid backup data: {cause}"),

    // Backup export & import
    BackupExportTitle => ("导出完整备份", "Export full backup"),
    BackupExportDesc => (
        "导出服务器、项目、命令仓库、已信任主机指纹以及应用与 AI 设置（不包含本机内置条目和对话记录）。",
        "Export servers, projects, custom commands, trusted host keys, and app & AI settings (excludes the built-in local host and chat logs)."
    ),
    BackupExportAction => ("选择保存位置并导出", "Choose location & export"),
    BackupExportExporting => ("正在导出…", "Exporting…"),
    BackupExportIncludeSummary => (
        "将包含 {servers} 台服务器、{projects} 个项目、{commands} 条命令、{hosts} 条主机指纹与 {providers} 个 AI 服务商配置",
        "Includes {servers} servers, {projects} projects, {commands} commands, {hosts} host keys, and {providers} AI providers"
    ),
    BackupExportNoSecrets => ("不导出密码与密钥（推荐）", "Exclude passwords & keys (recommended)"),
    BackupExportNoSecretsDesc => (
        "仅导出连接配置与规则，不含登录密码、私钥密码短语和 API Key。",
        "Exports connection configs and rules only; omits login passwords, key passphrases, and API keys."
    ),
    BackupExportEncrypted => ("使用导出口令加密包含密码与密钥", "Encrypt & include passwords & keys"),
    BackupExportEncryptedDesc => (
        "使用 PBKDF2-HMAC-SHA256 + AES-256-GCM 加密已保存的服务器密码、AI 账号密码和 API Key。",
        "Encrypts saved server passwords, AI account passwords, and API keys using PBKDF2-HMAC-SHA256 + AES-256-GCM."
    ),
    BackupExportPassphrase => ("设置导出口令", "Export passphrase"),
    BackupExportPassphrasePlaceholder => ("输入用于加密敏感凭据的口令", "Enter a passphrase to encrypt secrets"),
    BackupExportPassphraseConfirm => ("确认导出口令", "Confirm passphrase"),
    BackupExportPassphraseConfirmPlaceholder => ("再次输入口令", "Re-enter the passphrase"),
    BackupExportPassphraseRequired => ("请输入导出口令", "Enter an export passphrase"),
    BackupExportPassphraseMismatch => ("两次输入的口令不一致", "Passphrases do not match"),
    BackupExportSuccess => (
        "已导出备份：包含 {servers} 台服务器、{projects} 个项目、{commands} 条命令、{hosts} 条主机指纹",
        "Backup exported: {servers} servers, {projects} projects, {commands} commands, {hosts} host keys"
    ),
    BackupExportSuccessSecrets => ("（含 {count} 项加密凭据）", " ({count} encrypted secrets included)"),
    BackupImportTitle => ("导入备份", "Import backup"),
    BackupImportFileLabel => ("备份文件", "Backup file"),
    BackupImportChangeFile => ("更换文件", "Choose another"),
    BackupImportExportedAt => ("导出时间：{time}", "Exported at: {time}"),
    BackupImportAppendNotice => (
        "服务器、项目与命令将全部作为新条目追加，不会修改或覆盖任何已有项；已有主机指纹也会保留。",
        "Servers, projects, and commands will all be appended as new entries without modifying existing items; existing trusted host keys are preserved."
    ),
    BackupImportStatServers => ("服务器", "Servers"),
    BackupImportStatProjects => ("项目", "Projects"),
    BackupImportStatCommands => ("命令", "Commands"),
    BackupImportStatHosts => ("主机指纹", "Host keys"),
    BackupImportStatAiProviders => ("AI 服务商", "AI providers"),
    BackupImportEncryptedBadge => ("含加密凭据", "Encrypted secrets"),
    BackupImportPlainBadge => ("无密码数据", "No secrets"),
    BackupImportPassphrase => ("解密码口令", "Decryption passphrase"),
    BackupImportPassphrasePlaceholder => (
        "输入导出时设置的口令以恢复密码和 API Key",
        "Enter the export passphrase to restore passwords and API keys"
    ),
    BackupImportSkipSecrets => ("跳过加密凭据，仅导入非敏感配置", "Skip encrypted credentials and import configs only"),
    BackupImportOverwriteSettings => (
        "同时用备份覆盖本机的应用设置与 AI 全局配置（不勾选则仅补充未配置的服务商）",
        "Also overwrite local app settings and active AI config (otherwise only missing providers are added)"
    ),
    BackupImportAction => ("开始导入", "Import now"),
    BackupImportImporting => ("正在导入…", "Importing…"),
    BackupImportSuccess => (
        "导入完成：新增 {servers} 台服务器、{projects} 个项目、{commands} 条命令、{hosts} 条主机指纹",
        "Imported: {servers} servers, {projects} projects, {commands} commands, {hosts} host keys added"
    ),
    BackupImportSuccessSecrets => ("，恢复 {count} 项凭据", ", {count} secrets restored"),
    BackupDialogExportTitle => ("导出 FlintSSH 备份文件", "Export FlintSSH backup"),
    BackupDialogImportTitle => ("选择 FlintSSH 备份文件", "Select FlintSSH backup file"),
}

pub fn tr(locale: Locale, msg: Msg) -> &'static str {
    msg.template(locale)
}

pub fn trf(locale: Locale, msg: Msg, vars: &[(&str, &str)]) -> String {
    let template = msg.template(locale);
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find('}') {
            let key = &after_open[..close];
            if let Some((_, val)) = vars.iter().find(|(k, _)| *k == key) {
                out.push_str(val);
            } else {
                out.push('{');
                out.push_str(key);
                out.push('}');
            }
            rest = &after_open[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

pub fn describe_close_reason(locale: Locale, reason: &str, cause: Option<&str>) -> String {
    match reason {
        "remote_closed" => tr(locale, Msg::TerminalCloseReasonRemoteClosed).to_string(),
        "write_failed" => trf(
            locale,
            Msg::TerminalCloseReasonWriteFailed,
            &[("cause", cause.unwrap_or(""))],
        ),
        _ => tr(locale, Msg::TerminalCloseReasonUnknown).to_string(),
    }
}

fn json_str(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn json_u64(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_u64)
        .map(|n| n.to_string())
        .unwrap_or_else(|| "0".to_string())
}

fn labeled(locale: Locale, msg: Msg, cause: &str, fallback_message: &str) -> String {
    if cause.is_empty() {
        fallback_message.to_string()
    } else {
        trf(locale, msg, &[("cause", cause)])
    }
}

/// Translates any `AppError` into the active UI locale using the exact same rules
/// as `translateError` in `src/i18n/index.ts`.
pub fn translate_error(locale: Locale, err: &AppError) -> String {
    let Ok(val) = serde_json::to_value(err) else {
        return err.to_string();
    };
    let code = val.get("code").and_then(Value::as_str).unwrap_or("");
    let message = val
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let d = val.get("details").unwrap_or(&Value::Null);
    let cause = json_str(d, "cause");

    match code {
        "HOST_KEY_UNTRUSTED" => trf(
            locale,
            Msg::ErrorHostKeyUntrusted,
            &[("host", &json_str(d, "host")), ("port", &json_u64(d, "port"))],
        ),
        "HOST_KEY_CHANGED" => trf(
            locale,
            Msg::ErrorHostKeyChanged,
            &[("host", &json_str(d, "host")), ("port", &json_u64(d, "port"))],
        ),
        "AUTH_FAILED" => match d.get("reason").and_then(Value::as_str).unwrap_or("") {
            "password_required" => tr(locale, Msg::ErrorAuthPasswordRequired).to_string(),
            "no_saved_password" => tr(locale, Msg::ErrorAuthNoSavedPassword).to_string(),
            "invalid_credentials" => tr(locale, Msg::ErrorAuthInvalidCredentials).to_string(),
            "private_key_path_required" => {
                tr(locale, Msg::ErrorAuthPrivateKeyPathRequired).to_string()
            }
            "private_key_load_failed" => trf(
                locale,
                Msg::ErrorAuthPrivateKeyLoadFailed,
                &[("cause", &cause)],
            ),
            "public_key_rejected" => tr(locale, Msg::ErrorAuthPublicKeyRejected).to_string(),
            _ => tr(locale, Msg::ErrorAuthGeneric).to_string(),
        },
        "CONNECT_TIMEOUT" => trf(
            locale,
            Msg::ErrorConnectTimeout,
            &[
                ("host", &json_str(d, "host")),
                ("port", &json_u64(d, "port")),
                ("seconds", &json_u64(d, "seconds")),
            ],
        ),
        "FILE_EXISTS" => trf(locale, Msg::ErrorFileExists, &[("path", &json_str(d, "path"))]),
        "SFTP_UNAVAILABLE" => tr(locale, Msg::ErrorSftpUnavailable).to_string(),
        "IS_DIRECTORY" => trf(locale, Msg::ErrorIsDirectory, &[("name", &json_str(d, "name"))]),
        "FILE_TOO_LARGE_TO_EDIT" => {
            let size = d
                .get("size")
                .and_then(Value::as_u64)
                .map(crate::format::format_bytes)
                .unwrap_or_else(|| "0 B".to_string());
            let max = d
                .get("maxBytes")
                .and_then(Value::as_u64)
                .map(crate::format::format_bytes)
                .unwrap_or_else(|| "2 MB".to_string());
            trf(
                locale,
                Msg::ErrorFileTooLargeToEdit,
                &[("size", &size), ("max", &max)],
            )
        }
        "BINARY_FILE_NOT_EDITABLE" => trf(
            locale,
            Msg::ErrorBinaryFileNotEditable,
            &[("name", &json_str(d, "name"))],
        ),
        "TRANSFER_CANCELLED" => tr(locale, Msg::ErrorTransferCancelled).to_string(),
        "SESSION_NOT_FOUND" => tr(locale, Msg::ErrorSessionNotFound).to_string(),
        "INVALID_PATH" => match d.get("reason").and_then(Value::as_str).unwrap_or("") {
            "invalid_filename" => trf(
                locale,
                Msg::ErrorPathInvalidFilename,
                &[("name", &json_str(d, "name"))],
            ),
            "empty_or_nul_path" => tr(locale, Msg::ErrorPathEmptyOrNul).to_string(),
            "invalid_local_filename" => tr(locale, Msg::ErrorPathInvalidLocalFilename).to_string(),
            "delete_root_refused" => tr(locale, Msg::ErrorPathDeleteRootRefused).to_string(),
            _ => message,
        },
        "INVALID_INPUT" => labeled(locale, Msg::ErrorInvalidInput, &cause, &message),
        "KEYCHAIN_ERROR" => labeled(locale, Msg::ErrorKeychain, &cause, &message),
        "IO_ERROR" => labeled(locale, Msg::ErrorIo, &cause, &message),
        "SSH_ERROR" => labeled(locale, Msg::ErrorSsh, &cause, &message),
        "SFTP_ERROR" => labeled(locale, Msg::ErrorSftp, &cause, &message),
        "AI_ERROR" => labeled(locale, Msg::ErrorAi, &cause, &message),
        "AI_CANCELLED" => tr(locale, Msg::ErrorAiCancelled).to_string(),
        "BACKUP_ERROR" => match d.get("reason").and_then(Value::as_str).unwrap_or("") {
            "invalid_format" => tr(locale, Msg::ErrorBackupInvalidFormat).to_string(),
            "unsupported_version" => trf(
                locale,
                Msg::ErrorBackupUnsupportedVersion,
                &[("version", &json_u64(d, "version"))],
            ),
            "passphrase_required" => tr(locale, Msg::ErrorBackupPassphraseRequired).to_string(),
            "wrong_passphrase" => tr(locale, Msg::ErrorBackupWrongPassphrase).to_string(),
            "invalid_data" => trf(locale, Msg::ErrorBackupInvalidData, &[("cause", &cause)]),
            _ => message,
        },
        _ => message,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn extract_placeholders(template: &str) -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            let after_open = &rest[open + 1..];
            if let Some(close) = after_open.find('}') {
                set.insert(after_open[..close].to_string());
                rest = &after_open[close + 1..];
            } else {
                break;
            }
        }
        set
    }

    #[test]
    fn all_messages_match_placeholders_between_locales() {
        for &msg in ALL_MESSAGES {
            let zh = extract_placeholders(msg.template(Locale::ZhCn));
            let en = extract_placeholders(msg.template(Locale::EnUs));
            assert_eq!(zh, en, "placeholder mismatch for {msg:?}");
        }
    }

    #[test]
    fn translates_structured_error() {
        let err = AppError::InvalidInput("bad host".to_string());
        let zh = translate_error(Locale::ZhCn, &err);
        assert!(zh.contains("输入无效") && zh.contains("bad host"));
    }
}
