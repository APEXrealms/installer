# APEXrealms Web Installer

A lightweight, open-source, pure-Rust Windows bootstrapper (`~650 KB`) for [APEXrealms](https://apexrealms.com).

## Features & Security Architecture

- **Zero Bloat Native Win32 UI**: Built directly on `windows-sys` with WinHTTP over TLS — no bundled Electron/CEF runtime, no background services, and no administrator elevation (`asInvoker`).
- **Strict HTTPS-Only Transport**: Production builds only connect over HTTPS to verified allowlisted `apexrealms.com` / `play.apexrealms.com` endpoints.
- **Cryptographic Verification**: Every downloaded release is verified locally before execution using both:
  1. **Ed25519 digital signature verification** (`ed25519-dalek`) against the embedded APEXrealms public key.
  2. **Streaming SHA-256 integrity hash check** (`sha2`) verified during download.
- **Reproducible CI Builds**: Official release binaries are built directly from this public repository via GitHub Actions (`.github/workflows/release.yml`).

## Building from Source

Requirements: Rust (`stable-x86_64-pc-windows-msvc`).

```bash
cargo test
cargo build --release
```

The compiled executable is generated at `target/release/APEXrealms-Installer.exe`.

## Code Signing Policy

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

### Team Roles

- **Committers and Reviewers**: Project maintainers with write access to this GitHub repository.
- **Approvers**: Repository owners who review and approve release tags (`v*`) before triggering the automated signing workflow on GitHub Actions.

Only release artifacts built directly from tagged commits on GitHub Actions (`windows-latest`) are submitted for signing. Locally compiled binaries are never signed.

## Privacy Policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

Specifically:
- When launched by the user, the installer sends read-only HTTPS `GET` requests solely to retrieve the latest release metadata (`config.json`) and download the verified installer binary.
- No personal data, hardware identifiers, analytics, telemetry, or tracking information is ever collected or transmitted.

## License

Licensed under the [MIT License](LICENSE).
