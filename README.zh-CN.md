<div align="center">
  <img src="./icons/icon.png" width="84" height="84" alt="FlintSSH Logo" />
  <h1>FlintSSH</h1>
  <p><strong>基于纯 Rust 与 Slint 构建的原生高性能 SSH、SFTP 与 AI 运维桌面工作台。</strong></p>
  <p>
    零 Electron / WebView 内存开销 · 服务端零安装零侵入 · 专注日常服务器运维效率
  </p>
  <p>
    <a href="./README.md">English</a> · <strong>简体中文</strong>
  </p>
</div>

---

## 项目简介

**FlintSSH** 是一款完全使用 **Rust** 编写、采用 **Slint** 原生渲染界面的跨平台桌面 SSH 与 SFTP 客户端。相比基于 Electron 或 WebView 的终端工具，FlintSSH 编译为单一原生可执行文件，启动迅速、内存占用极低，并通过 `russh` 与 `russh-sftp` 直接实现全异步流式加密传输，无需在远端服务器安装任何代理程序。

## 核心特性

- **原生 VT100 终端与本机 Shell**
  - 支持多服务器会话标签页、单会话多终端子标签页，并内置**本机（Local Machine）**原生 PTY 终端。
  - 严格的等宽网格对齐渲染，完整支持 ANSI 16 / 256 / TrueColor 真彩色、中日韩宽字符、括号粘贴（Bracketed Paste）、回滚历史及多种配色与光标样式。
  - **命令块自动识别**：自动框选每条命令及其输出，悬停即可一键复制整块输出或直接发送给 AI 排查。
  - **智能命令补全**：融合「自定义命令仓库 + 最近执行历史 + 远端 `$PATH` 可执行命令」实时联想。

- **流式 SFTP 文件管理与内置文件编辑器**
  - 左侧目录树（支持一键在当前终端 `cd` 跳转）+ 右侧高密度文件列表，远程与本机体验一致。
  - 多文件并发流式上传/下载，实时展示速率与进度，支持覆盖确认与随时取消并自动清理残余临时文件。
  - **文件直接编辑**：双击文件或点击行内「编辑」按钮即可在内置编辑器中直接修改配置或查看日志，支持 `Ctrl+S` 直接写回服务器、`Ctrl+F` 大小写不敏感搜索跳转、自动换行切换、`LF` / `CRLF` 换行符保留与切换、新建空文件即开即写，并自带二进制（NUL）拦截与 `2 MiB` 超大文件保护。

- **SSH 端口转发（隧道管理）**
  - 支持本地转发（`-L`）、远程转发（`-R`）与动态 SOCKS5 代理（`-D`）。
  - 支持将常用转发规则随服务器配置持久化保存，或按需开启仅限当次会话的临时隧道。

- **围绕「项目」工作的 AI 运维助手**
  - 按**项目**组织多台关联服务器并持久化对话历史。
  - 开箱支持所有 OpenAI 兼容接口（DeepSeek、OpenAI、Google Gemini、OpenRouter、硅基流动、阿里云百炼 Qwen、火山方舟、智谱 GLM、Kimi、MiniMax、xAI、Groq，以及本地 **Ollama**、**LM Studio** 或自建网关）。
  - **三级命令执行权限护栏**：支持「逐条确认」「只读自动（推荐：排查类只读命令自动运行，写操作仍需人工批准）」「全部自动」，自动高亮高风险命令，并支持为 AI 配置**独立的低权限 SSH 登录账号**。

- **本地零信任安全设计**
  - **TOFU 主机指纹校验**：按密钥算法独立记录 SHA-256 公钥指纹，指纹异常变更时强提醒拦截中间人攻击。
  - **`~/.ssh/config` 一键导入**：自动解析现有 OpenSSH `Host` 配置（含 `Include` 指令）。
  - **本机加密凭据库**：登录密码、私钥密码短语与 API Key 均不写入明文配置文件，全部通过系统密钥环（Windows 凭据管理器 / macOS 钥匙串 / Linux Secret Service）结合 **AES-256-GCM** 本地加密存储。
  - **端到端加密备份迁移**：支持完整配置导出与纯追加式安全导入，敏感凭据采用 **PBKDF2-HMAC-SHA256（`210,000` 次迭代）+ AES-256-GCM** 口令加密。
  - **应用内自动检查与热更新**：自动检测 GitHub Releases 新版本并在顶栏轻量提醒，支持后台流式下载、SHA-256 完整性校验与一键原地替换重启更新。

## 常用快捷键

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl+K` | 全局快速搜索（项目、服务器、对话、快捷命令） |
| `Ctrl+N` | 快速连接 SSH 服务器 |
| `Ctrl+B` | 展开 / 收起左侧项目栏 |
| `Ctrl+E` | 展开 / 收起底部 SFTP 文件面板 |
| `Ctrl+J` | 展开 / 收起 AI 助手面板 |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | 终端内复制选区 / 粘贴剪贴板 |
| `Ctrl+S` / `Ctrl+F` | 内置文件编辑器中保存文件 / 查找文本 |

## 从源码构建

### 环境要求

- **Rust** `1.80+`（推荐使用 `rustup` 安装）
- **Linux 额外系统依赖**（Ubuntu / Debian）：
  ```bash
  sudo apt-get update
  sudo apt-get install -y pkg-config cmake clang libssl-dev libdbus-1-dev libfontconfig1-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev libgbm-dev libdrm-dev libinput-dev libudev-dev libseat-dev libgl1-mesa-dev libegl1-mesa-dev
  ```

### 测试与编译

```bash
# 运行全部单元测试
cargo test --lib

# 编译优化后的发布版二进制
cargo build --release
```

编译产物位于 `target/release/flint-ssh`（Windows 下为 `target\release\flint-ssh.exe`）。

## 安全说明

有关凭据加密架构与安全漏洞报告方式，请参阅 [SECURITY.md](./SECURITY.md)。

## 致谢与开源协议

- 界面基于 [**Slint**](https://slint.dev) 构建，遵循 [Slint Royalty-Free Desktop, Mobile, and Web Applications License 2.0](https://slint.dev/GetStarted#licensing)。
- SSH 与 SFTP 协议栈基于 [`russh`](https://github.com/Eugeny/russh) 与 [`russh-sftp`](https://github.com/AspectUnk/russh-sftp)。
- **FlintSSH** 源代码基于 [MIT License](./LICENSE) 开源发布。
