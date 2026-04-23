# rust-remote-tool

A small Rust CLI that connects to a remote host over SSH and supports:

- executing a remote command
- opening an interactive remote shell
- basic SFTP operations

It uses the `ssh2` crate, which talks to SSH/SFTP through libssh2.

## Build

Install Rust first if `cargo` is not available:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Then build:

```bash
cd rust-remote-tool
cargo build --release
```

The binary will be at:

```bash
target/release/rust-remote-tool
```

## Authentication

The tool supports:

- password auth with `--password` or an interactive password prompt
- private key auth with `--key`
- ssh-agent auth when no password/key is provided
- optional host key pinning with `--host-key-sha256`

Examples below assume:

```bash
export HOST=example.com
export USER=deploy
```

## Execute A Command

```bash
cargo run -- --host "$HOST" --user "$USER" exec "uname -a"
```

With a private key:

```bash
cargo run -- --host "$HOST" --user "$USER" --key ~/.ssh/id_ed25519 exec "df -h"
```

Pin the host key after checking the fingerprint out-of-band:

```bash
cargo run -- --host "$HOST" --user "$USER" --host-key-sha256 SHA256:abc123... exec "whoami"
```

## Interactive Shell

```bash
cargo run -- --host "$HOST" --user "$USER" shell
```

The shell command requests a remote PTY and forwards local stdin/stdout to the remote session.

## SFTP

List a directory:

```bash
cargo run -- --host "$HOST" --user "$USER" sftp ls /tmp
```

Download a file:

```bash
cargo run -- --host "$HOST" --user "$USER" sftp get /tmp/remote.log ./remote.log
```

Upload a file:

```bash
cargo run -- --host "$HOST" --user "$USER" sftp put ./local.txt /tmp/local.txt
```

Create and remove directories/files:

```bash
cargo run -- --host "$HOST" --user "$USER" sftp mkdir /tmp/demo
cargo run -- --host "$HOST" --user "$USER" sftp rm /tmp/local.txt
cargo run -- --host "$HOST" --user "$USER" sftp rmdir /tmp/demo
```

Rename a remote path:

```bash
cargo run -- --host "$HOST" --user "$USER" sftp rename /tmp/a.txt /tmp/b.txt
```

Change permissions:

```bash
cargo run -- --host "$HOST" --user "$USER" sftp chmod /tmp/script.sh 755
```

## Notes

This is a practical prototype, not a polished production SSH client. Production hardening should add:

- strict host key verification against `known_hosts`; current code supports explicit SHA256 pinning
- connection keepalive and reconnect handling
- better terminal resize handling
- transfer progress and resumable upload/download
- structured logging and audit logs

## Desktop App

A Tauri desktop app prototype also exists at:

```bash
/Users/viking/rust-remote-tool/desktop-app
```

Run it with:

```bash
cd /Users/viking/rust-remote-tool/desktop-app
npm install
npm run dev
```

Current desktop features:

- SSH connection test
- remote command execution in the terminal panel
- persistent SSH shell session with remote PTY
- SFTP directory listing
- SFTP upload by local path or native file drop
- SFTP download to a chosen local directory
