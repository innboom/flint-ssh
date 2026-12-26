# Security Policy

## Local Security Architecture

FlintSSH is a client-only desktop application with no telemetry or cloud sync servers:

- **Credential Storage**: Server passwords, private-key passphrases, dedicated AI login passwords, and AI provider API keys are never written to plain-text JSON configuration files (`profiles.json`, `ai_config.json`, `settings.json`). Secrets are encrypted with **AES-256-GCM** using a 256-bit master key protected by the operating system's native credential store (Windows Credential Manager, macOS Keychain, or Linux Secret Service).
- **Memory Hygiene**: Request payloads and decrypted temporary buffers carrying sensitive credentials use `zeroize` to scrub secrets from memory on drop. `Debug` implementations on credential-bearing structs automatically redact secret fields.
- **Host Key Verification (TOFU)**: SSH connections verify server public-key SHA-256 fingerprints per algorithm against local `known_hosts.json` and halt connection establishment when a previously trusted host key changes.
- **Encrypted Backups**: Optional credential exports derive a 256-bit key via **PBKDF2-HMAC-SHA256** (`210,000` iterations, random 128-bit salt) and encrypt secret payloads with **AES-256-GCM** (random 96-bit nonce).
- **AI Command Guardrails**: AI tool calls never execute silently unless explicitly configured by the user. By default (*Ask each time*) or in *Read-only auto* mode, state-modifying and destructive shell commands require explicit human confirmation, and cross-host / HTTPS-downgrade HTTP redirects on AI API requests are blocked.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for suspected security vulnerabilities.

Instead, please report vulnerabilities privately through **GitHub Security Advisories** (`Security` tab → `Report a vulnerability` on this repository). Include steps to reproduce, affected OS/version, and potential impact.
