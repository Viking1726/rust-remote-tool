# Desktop Preview

This is a dependency-free preview of the Tauri-style desktop app for the SSH/SFTP tool.

It shows the intended product shape:

- a remote terminal surface
- a remote file browser
- a local drop zone for drag-and-drop uploads
- transfer queue feedback
- clipboard-style paste handling for copied file paths

## Run

```bash
cd /Users/viking/rust-remote-tool/desktop-preview
python3 -m http.server 5173
```

Open:

```text
http://127.0.0.1:5173
```

## What Is Real Here

This preview runs entirely in the browser. It does not connect to SSH yet.

The next step is to move the same UI into a Tauri app and connect these actions to the existing Rust SSH/SFTP code:

- `Connect` -> create SSH session
- terminal input -> SSH shell channel
- file browser -> SFTP `readdir`
- drag/drop upload -> SFTP `put`
- download button -> SFTP `get`
