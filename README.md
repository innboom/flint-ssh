<div align="center">
  <img src="./icons/icon.png" width="84" height="84" alt="FlintSSH Logo" />
  <h1>FlintSSH</h1>
  <p><strong>Native pure-Rust &amp; Slint SSH, SFTP, and AI operations workbench.</strong></p>
  <p>
    Zero Electron/WebView overhead · Zero server-side footprint · Built for daily infrastructure work
  </p>
  <p>
    <strong>English</strong> · <a href="./README.zh-CN.md">简体中文</a>
  </p>
</div>

---

## Overview

**FlintSSH** is a native desktop SSH & SFTP client written entirely in **Rust** with a GPU-accelerated **Slint** UI. Unlike WebView- or Electron-based terminal wrappers, FlintSSH compiles down to a single native executable with instant startup, minimal memory footprint, and direct streaming transport over `russh` and `russh-sftp`.

Nothing is installed or left behind on remote servers.

## Key Features

- **Native Terminal & Local PTY**
  - Multi-session tabs and multiple concurrent shell sub-tabs per server, plus a built-in **Local Machine** PTY shell.
  - Grid-locked VT100 terminal renderer supporting ANSI 16 / 256 / TrueColor, CJK wide glyphs, bracketed paste, scrollback, and customizable color schemes & cursor styles.
  - **Automatic Command Blocks**: Groups executed commands and their output for one-click copying or sending context directly to the AI assistant.
  - **Smart Completion**: Combines your custom command library, recent history, and remote `$PATH` binaries.

- **Streaming SFTP & Built-in File Editor**
  - Collapsible folder tree (`cd` in terminal with one click) paired with a high-density file browser.
  - Concurrent streaming uploads/downloads with live throughput, progress tracking, overwrite protection, and cancellation.
  - **Direct In-App Text Editing**: Double-click or click Edit on remote/local config and log files to edit in place with `Ctrl+S` save, `Ctrl+F` search & jump, word-wrap toggle, `LF` / `CRLF` line-ending preservation, unsaved-change protection, and automatic binary / `> 2 MiB` file safeguards.

- **SSH Port Forwarding**
  - Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`) tunnels.
  - Persist per-server forwarding rules or spin up temporary session-only tunnels on demand.

- **Project-Oriented AI Operations Assistant**
  - Organize multi-server environments into **Projects** with persistent conversation history.
  - Works with any OpenAI-compatible endpoint (DeepSeek, OpenAI, Google Gemini, OpenRouter, SiliconFlow, Qwen/DashScope, Volcengine, Zhipu, Moonshot, MiniMax, xAI, Groq, local **Ollama**, **LM Studio**, or custom gateways).
  - **3-Tier Execution Guardrails**: *Ask each time*, *Read-only auto* (safe diagnostic commands run automatically while writes/restarts still require approval), or *Run everything*, plus destructive-command highlighting and an optional **dedicated AI SSH login account**.

- **Security-First Local Storage**
  - **TOFU Host-Key Verification**: Per-algorithm SHA-256 host key tracking (`known_hosts`) with prominent MITM key-change warnings.
  - **OpenSSH Config Import**: One-click `Host` import from `~/.ssh/config` (including `Include` directives).
  - **Encrypted Secret Vault**: Passwords, key passphrases, and API keys are encrypted locally with **AES-256-GCM** backed by the OS Keychain (Windows Credential Manager, macOS Keychain, Linux Secret Service).
  - **Encrypted Portable Backups**: Export and append-only import of full workspace configuration with **PBKDF2-HMAC-SHA256 (`210,000` iterations) + AES-256-GCM** credential encryption.
  - **Built-in Self-Updater**: Automatic background GitHub Release update checks, SHA-256 package verification, streaming background download, and one-click in-place binary replacement & restart.

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` | Quick Search (projects, servers, chats, saved commands) |
| `Ctrl+N` | Quick Connect SSH |
| `Ctrl+B` | Toggle left sidebar |
| `Ctrl+E` | Toggle SFTP file browser pane |
| `Ctrl+J` | Toggle AI assistant panel |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy selection / Paste in terminal |
| `Ctrl+S` / `Ctrl+F` | Save file / Find in built-in file editor |

## Building from Source

### Prerequisites

- **Rust** `1.80+` (`rustup`)
- **Linux additional system packages** (Ubuntu / Debian):
  ```bash
  sudo apt-get update
  sudo apt-get install -y pkg-config cmake clang libssl-dev libdbus-1-dev libfontconfig1-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcursor-dev libxi-dev libxrandr-dev libgbm-dev libdrm-dev libinput-dev libudev-dev libseat-dev libgl1-mesa-dev libegl1-mesa-dev
  ```

### Run & Build

```bash
# Run unit tests
cargo test --lib

# Build optimized native executable
cargo build --release
```

The compiled binary is output to `target/release/flint-ssh` (`target\release\flint-ssh.exe` on Windows).

## Security

See [SECURITY.md](./SECURITY.md) for details on credential storage, cryptographic primitives, and vulnerability reporting.

## Acknowledgements & License

- UI powered by [**Slint**](https://slint.dev) under the [Slint Royalty-Free Desktop, Mobile, and Web Applications License 2.0](https://slint.dev/GetStarted#licensing).
- SSH & SFTP transport powered by [`russh`](https://github.com/Eugeny/russh) and [`russh-sftp`](https://github.com/AspectUnk/russh-sftp).
- Source code of **FlintSSH** is licensed under the [MIT License](./LICENSE).
