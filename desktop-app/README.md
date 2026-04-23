# CyberV Shell

Tauri desktop shell for the Rust SSH/SFTP prototype.

## Run

```bash
cd /Users/viking/rust-remote-tool/desktop-app
npm install
npm run dev
```

## Current Real Features

- SSH connection test
- remote command execution
- persistent SSH shell session with PTY
- terminal-first saved host manager (`Hosts` button / `hosts` command)
- saved host credentials per address (password / key passphrase)
- SFTP directory listing
- SFTP upload from local paths
- native Tauri file drag/drop path handling
- SFTP download to a local directory path

## Next Features

- persistent connection profiles
- xterm.js interactive shell stream
- recursive folder upload/sync
- known_hosts integration
- transfer progress from Rust to the UI
