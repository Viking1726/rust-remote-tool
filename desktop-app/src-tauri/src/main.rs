use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::Shutdown;
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine as _,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use ssh2::{ErrorCode, ExtendedData, FileStat, OpenFlags, OpenType, Session};
use tauri::Emitter;
use tauri_plugin_updater::UpdaterExt;

const KEYCHAIN_SERVICE: &str = "com.viking.cybervshell";
const KEYCHAIN_ACCOUNT: &str = "saved-hosts-secrets-v1";
const TRANSFER_BUFFER_SIZE: usize = 512 * 1024;
const SHELL_SCROLLBACK_MAX_BYTES: usize = 64 * 1024;
const SSH_KEEPALIVE_INTERVAL_SECS: u32 = 15;
#[cfg(unix)]
const JUMP_BRIDGE_BUFFER_SIZE: usize = 128 * 1024;

type Shells = Arc<Mutex<HashMap<u64, ShellHandle>>>;

#[derive(Default)]
struct ShellRegistry {
    next_id: AtomicU64,
    active_shell_id: AtomicU64,
    ai_control_enabled: AtomicBool,
    shells: Shells,
}

struct ShellHandle {
    requests: mpsc::Sender<ShellRequest>,
    stop: Arc<AtomicBool>,
    title: String,
    config: SshConfig,
    recent_output: Arc<Mutex<String>>,
}

enum ShellRequest {
    Input(String),
    Resize { cols: u32, rows: u32 },
    ProbePwd(mpsc::Sender<Result<String, String>>),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShellOutputEvent {
    shell_id: u64,
    data: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShellClosedEvent {
    shell_id: u64,
    reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferProgressEvent {
    kind: String,
    file_name: String,
    transferred_bytes: u64,
    total_bytes: u64,
    speed_bytes_per_sec: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostSecretEntry {
    #[serde(default)]
    password: String,
    #[serde(default)]
    passphrase: String,
    #[serde(default)]
    sudo_password: String,
    #[serde(default)]
    jump_password: String,
    #[serde(default)]
    jump_passphrase: String,
}

type HostSecretMap = HashMap<String, HostSecretEntry>;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SshConfig {
    host: String,
    port: u16,
    user: String,
    password: Option<String>,
    key: Option<String>,
    passphrase: Option<String>,
    host_key_sha256: Option<String>,
    jump: Option<JumpConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JumpConfig {
    host: String,
    port: u16,
    user: String,
    password: Option<String>,
    key: Option<String>,
    passphrase: Option<String>,
    host_key_sha256: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConnectionInfo {
    host: String,
    port: u16,
    user: String,
    host_key_sha256: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExecResult {
    output: String,
    exit_status: i32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoteEntry {
    name: String,
    path: String,
    size: Option<u64>,
    is_dir: bool,
    perm: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferResult {
    local_path: String,
    remote_path: String,
    bytes: u64,
    total_bytes: u64,
    mode: TransferMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum TransferMode {
    Fresh,
    Resumed,
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResumeAction {
    StartOver,
    ResumeFrom(u64),
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadAction {
    StartOver,
    ResumeFrom(u64),
    FinalizePart,
    SkipExisting,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadBlob {
    name: String,
    data_base64: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShellOpenResult {
    shell_id: u64,
}

#[tauri::command]
async fn connect_test(config: SshConfig) -> Result<ConnectionInfo, String> {
    run_blocking(move || connect_test_inner(config)).await
}

fn connect_test_inner(config: SshConfig) -> Result<ConnectionInfo, String> {
    let session = connect(&config).map_err(format_error)?;
    let host_key_sha256 = host_key_sha256(&session).map_err(format_error)?;

    Ok(ConnectionInfo {
        host: config.host,
        port: config.port,
        user: config.user,
        host_key_sha256,
    })
}

#[tauri::command]
async fn exec_remote(config: SshConfig, command: String) -> Result<ExecResult, String> {
    run_blocking(move || exec_remote_inner(config, command)).await
}

fn exec_remote_inner(config: SshConfig, command: String) -> Result<ExecResult, String> {
    let session = connect(&config).map_err(format_error)?;
    let mut channel = session.channel_session().map_err(format_error)?;
    channel
        .handle_extended_data(ExtendedData::Merge)
        .map_err(format_error)?;
    channel.exec(&command).map_err(format_error)?;

    let mut output = Vec::new();
    channel.read_to_end(&mut output).map_err(format_error)?;
    channel.wait_close().map_err(format_error)?;
    let exit_status = channel.exit_status().map_err(format_error)?;

    Ok(ExecResult {
        output: String::from_utf8_lossy(&output).to_string(),
        exit_status,
    })
}

#[tauri::command]
async fn sftp_list(config: SshConfig, remote_path: String) -> Result<Vec<RemoteEntry>, String> {
    run_blocking(move || sftp_list_inner(config, remote_path)).await
}

fn sftp_list_inner(config: SshConfig, remote_path: String) -> Result<Vec<RemoteEntry>, String> {
    let session = connect(&config).map_err(format_error)?;
    let sftp = session.sftp().map_err(format_error)?;
    let base = PathBuf::from(remote_path);
    let mut entries = sftp
        .readdir(&base)
        .with_context(|| format!("list remote directory {}", base.display()))
        .map_err(format_error)?;

    entries.sort_by(|left, right| left.0.cmp(&right.0));

    Ok(entries
        .into_iter()
        .filter_map(|(path, stat)| remote_entry(path, stat))
        .collect())
}

#[tauri::command]
async fn sftp_upload_paths(
    app: tauri::AppHandle,
    config: SshConfig,
    local_paths: Vec<String>,
    remote_dir: String,
) -> Result<Vec<TransferResult>, String> {
    run_blocking(move || sftp_upload_paths_inner(&app, config, local_paths, remote_dir)).await
}

fn sftp_upload_paths_inner(
    app: &tauri::AppHandle,
    config: SshConfig,
    local_paths: Vec<String>,
    remote_dir: String,
) -> Result<Vec<TransferResult>, String> {
    let session = connect(&config).map_err(format_error)?;
    let sftp = session.sftp().map_err(format_error)?;
    let mut results = Vec::new();

    for local_path in local_paths {
        let local = expand_home(&local_path);
        if local.is_dir() {
            return Err(format!(
                "folder upload is not implemented yet: {}",
                local.display()
            ));
        }

        let file_name = local
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| format!("cannot infer file name: {}", local.display()))?;
        let remote = join_remote_path(&remote_dir, file_name);
        let total_bytes = local
            .metadata()
            .with_context(|| format!("stat {}", local.display()))
            .map_err(format_error)?
            .len();
        let resume_action = decide_resume_action(
            total_bytes,
            remote_file_size_if_exists(&sftp, Path::new(&remote)).map_err(format_error)?,
        );

        let bytes = match resume_action {
            ResumeAction::StartOver => {
                let mut local_file = File::open(&local)
                    .with_context(|| format!("open {}", local.display()))
                    .map_err(format_error)?;
                let mut remote_file = open_remote_file_for_overwrite(&sftp, Path::new(&remote))
                    .with_context(|| format!("create remote file {remote}"))
                    .map_err(format_error)?;
                copy_with_progress(
                    &mut local_file,
                    &mut remote_file,
                    app,
                    "upload",
                    file_name,
                    0,
                    total_bytes,
                )
                .map_err(format_error)?
            }
            ResumeAction::ResumeFrom(offset) => {
                let mut local_file = File::open(&local)
                    .with_context(|| format!("open {}", local.display()))
                    .map_err(format_error)?;
                local_file
                    .seek(SeekFrom::Start(offset))
                    .with_context(|| format!("seek {}", local.display()))
                    .map_err(format_error)?;
                let mut remote_file = open_remote_file_for_resume(&sftp, Path::new(&remote))
                    .with_context(|| format!("open remote file {remote} for resume"))
                    .map_err(format_error)?;
                remote_file
                    .seek(SeekFrom::Start(offset))
                    .with_context(|| format!("seek remote file {remote}"))
                    .map_err(format_error)?;
                copy_with_progress(
                    &mut local_file,
                    &mut remote_file,
                    app,
                    "upload",
                    file_name,
                    offset,
                    total_bytes,
                )
                .map_err(format_error)?
            }
            ResumeAction::Skip => 0,
        };

        results.push(TransferResult {
            local_path: local.display().to_string(),
            remote_path: remote,
            bytes,
            total_bytes,
            mode: transfer_mode_from_resume_action(resume_action),
        });
    }

    Ok(results)
}

#[tauri::command]
async fn sftp_upload_blobs(
    app: tauri::AppHandle,
    config: SshConfig,
    files: Vec<UploadBlob>,
    remote_dir: String,
) -> Result<Vec<TransferResult>, String> {
    run_blocking(move || sftp_upload_blobs_inner(&app, config, files, remote_dir)).await
}

fn sftp_upload_blobs_inner(
    app: &tauri::AppHandle,
    config: SshConfig,
    files: Vec<UploadBlob>,
    remote_dir: String,
) -> Result<Vec<TransferResult>, String> {
    let session = connect(&config).map_err(format_error)?;
    let sftp = session.sftp().map_err(format_error)?;
    let mut results = Vec::new();

    for file in files {
        let file_name = Path::new(&file.name)
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| format!("cannot infer file name: {}", file.name))?;
        let file_bytes = STANDARD
            .decode(file.data_base64.as_bytes())
            .with_context(|| format!("decode {}", file.name))
            .map_err(format_error)?;
        let total_bytes = file_bytes.len() as u64;
        let remote = join_remote_path(&remote_dir, file_name);
        let resume_action = decide_resume_action(
            total_bytes,
            remote_file_size_if_exists(&sftp, Path::new(&remote)).map_err(format_error)?,
        );
        let bytes = match resume_action {
            ResumeAction::StartOver => {
                let mut remote_file = open_remote_file_for_overwrite(&sftp, Path::new(&remote))
                    .with_context(|| format!("create remote file {remote}"))
                    .map_err(format_error)?;
                let mut cursor = io::Cursor::new(file_bytes);
                copy_with_progress(
                    &mut cursor,
                    &mut remote_file,
                    app,
                    "upload",
                    file_name,
                    0,
                    total_bytes,
                )
                .map_err(format_error)?
            }
            ResumeAction::ResumeFrom(offset) => {
                let mut remote_file = open_remote_file_for_resume(&sftp, Path::new(&remote))
                    .with_context(|| format!("open remote file {remote} for resume"))
                    .map_err(format_error)?;
                remote_file
                    .seek(SeekFrom::Start(offset))
                    .with_context(|| format!("seek remote file {remote}"))
                    .map_err(format_error)?;
                let mut cursor = io::Cursor::new(file_bytes);
                cursor
                    .seek(SeekFrom::Start(offset))
                    .with_context(|| format!("seek upload buffer {}", file.name))
                    .map_err(format_error)?;
                copy_with_progress(
                    &mut cursor,
                    &mut remote_file,
                    app,
                    "upload",
                    file_name,
                    offset,
                    total_bytes,
                )
                .map_err(format_error)?
            }
            ResumeAction::Skip => 0,
        };

        results.push(TransferResult {
            local_path: file.name,
            remote_path: remote,
            bytes,
            total_bytes,
            mode: transfer_mode_from_resume_action(resume_action),
        });
    }

    Ok(results)
}

#[tauri::command]
async fn sftp_download_path(
    app: tauri::AppHandle,
    config: SshConfig,
    remote_path: String,
    local_dir: String,
) -> Result<TransferResult, String> {
    run_blocking(move || sftp_download_path_inner(&app, config, remote_path, local_dir)).await
}

fn sftp_download_path_inner(
    app: &tauri::AppHandle,
    config: SshConfig,
    remote_path: String,
    local_dir: String,
) -> Result<TransferResult, String> {
    let session = connect(&config).map_err(format_error)?;
    let sftp = session.sftp().map_err(format_error)?;
    let remote = PathBuf::from(&remote_path);
    let file_name = remote
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| format!("cannot infer remote file name: {remote_path}"))?;
    let local = expand_home(&local_dir).join(file_name);
    let part = download_part_path(&local);
    let remote_size = sftp
        .stat(&remote)
        .with_context(|| format!("stat remote file {remote_path}"))
        .map_err(format_error)?
        .size
        .ok_or_else(|| format!("remote file size is unavailable: {remote_path}"))?;
    let download_action = decide_download_action(
        remote_size,
        local_file_size_if_exists(&local).map_err(format_error)?,
        local_file_size_if_exists(&part).map_err(format_error)?,
    );

    let bytes = match download_action {
        DownloadAction::SkipExisting => 0,
        DownloadAction::FinalizePart => {
            replace_local_file(&part, &local).map_err(format_error)?;
            0
        }
        DownloadAction::StartOver => {
            let mut remote_file = sftp
                .open(&remote)
                .with_context(|| format!("open remote file {remote_path}"))
                .map_err(format_error)?;
            let mut local_file = File::create(&part)
                .with_context(|| format!("create {}", part.display()))
                .map_err(format_error)?;
            let bytes = copy_with_progress(
                &mut remote_file,
                &mut local_file,
                app,
                "download",
                file_name,
                0,
                remote_size,
            )
            .map_err(format_error)?;
            replace_local_file(&part, &local).map_err(format_error)?;
            bytes
        }
        DownloadAction::ResumeFrom(offset) => {
            let mut remote_file = sftp
                .open(&remote)
                .with_context(|| format!("open remote file {remote_path}"))
                .map_err(format_error)?;
            remote_file
                .seek(SeekFrom::Start(offset))
                .with_context(|| format!("seek remote file {remote_path}"))
                .map_err(format_error)?;
            let mut local_file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .open(&part)
                .with_context(|| format!("open {}", part.display()))
                .map_err(format_error)?;
            local_file
                .seek(SeekFrom::Start(offset))
                .with_context(|| format!("seek {}", part.display()))
                .map_err(format_error)?;
            let bytes = copy_with_progress(
                &mut remote_file,
                &mut local_file,
                app,
                "download",
                file_name,
                offset,
                remote_size,
            )
            .map_err(format_error)?;
            replace_local_file(&part, &local).map_err(format_error)?;
            bytes
        }
    };

    Ok(TransferResult {
        local_path: local.display().to_string(),
        remote_path,
        bytes,
        total_bytes: remote_size,
        mode: transfer_mode_from_download_action(download_action),
    })
}

fn copy_with_progress<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    app: &tauri::AppHandle,
    kind: &str,
    file_name: &str,
    initial_offset: u64,
    total_bytes: u64,
) -> io::Result<u64> {
    let mut buffer = vec![0_u8; TRANSFER_BUFFER_SIZE];
    let mut copied: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    loop {
        let filled = read_full_chunk(reader, &mut buffer)?;
        if filled == 0 {
            break;
        }

        writer.write_all(&buffer[..filled])?;
        copied += filled as u64;

        let now = Instant::now();
        if now.duration_since(last_emit) >= Duration::from_millis(100)
            || initial_offset + copied >= total_bytes
        {
            let elapsed_secs = started.elapsed().as_secs_f64().max(0.001);
            let speed_bytes_per_sec = (copied as f64 / elapsed_secs) as u64;
            let _ = app.emit(
                "transfer-progress",
                TransferProgressEvent {
                    kind: kind.to_string(),
                    file_name: file_name.to_string(),
                    transferred_bytes: initial_offset + copied,
                    total_bytes,
                    speed_bytes_per_sec,
                },
            );
            last_emit = now;
        }
    }

    writer.flush()?;
    Ok(copied)
}

fn read_full_chunk<R: Read>(reader: &mut R, buffer: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

#[tauri::command]
fn shell_open(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<ShellRegistry>>,
    config: SshConfig,
    cols: u32,
    rows: u32,
    title: Option<String>,
) -> Result<ShellOpenResult, String> {
    shell_open_inner(app, &state, config, cols, rows, title)
}

fn shell_open_inner(
    app: tauri::AppHandle,
    state: &ShellRegistry,
    config: SshConfig,
    cols: u32,
    rows: u32,
    title: Option<String>,
) -> Result<ShellOpenResult, String> {
    let shell_id = state.next_id.fetch_add(1, Ordering::SeqCst) + 1;
    let (request_tx, request_rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let recent_output = Arc::new(Mutex::new(String::new()));
    let shells = Arc::clone(&state.shells);
    let session_title = title
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| format!("{}@{}", config.user, config.host));

    let thread_stop = Arc::clone(&stop);
    let thread_output = Arc::clone(&recent_output);
    let thread_config = config.clone();
    thread::spawn(move || {
        run_shell_thread(
            app,
            shell_id,
            shells,
            thread_config,
            cols,
            rows,
            request_rx,
            thread_output,
            thread_stop,
        );
    });

    let handle = ShellHandle {
        requests: request_tx,
        stop,
        title: session_title,
        config,
        recent_output,
    };
    state
        .shells
        .lock()
        .map_err(|_| "shell registry lock poisoned".to_string())?
        .insert(shell_id, handle);
    state.active_shell_id.store(shell_id, Ordering::SeqCst);

    Ok(ShellOpenResult { shell_id })
}

#[tauri::command]
fn shell_set_active(
    state: tauri::State<'_, Arc<ShellRegistry>>,
    shell_id: Option<u64>,
) -> Result<(), String> {
    state
        .active_shell_id
        .store(shell_id.unwrap_or(0), Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
fn get_ai_control_enabled(state: tauri::State<'_, Arc<ShellRegistry>>) -> bool {
    state.ai_control_enabled.load(Ordering::SeqCst)
}

#[tauri::command]
fn set_ai_control_enabled(
    state: tauri::State<'_, Arc<ShellRegistry>>,
    enabled: bool,
) -> bool {
    state.ai_control_enabled.store(enabled, Ordering::SeqCst);
    enabled
}

#[tauri::command]
fn shell_write(
    state: tauri::State<'_, Arc<ShellRegistry>>,
    shell_id: u64,
    input: String,
) -> Result<(), String> {
    shell_write_inner(&state, shell_id, input)
}

fn shell_write_inner(state: &ShellRegistry, shell_id: u64, input: String) -> Result<(), String> {
    let shells = state
        .shells
        .lock()
        .map_err(|_| "shell registry lock poisoned".to_string())?;
    let shell = shells
        .get(&shell_id)
        .ok_or_else(|| format!("shell #{shell_id} not found"))?;
    shell
        .requests
        .send(ShellRequest::Input(input))
        .map_err(|_| format!("shell #{shell_id} input channel closed"))
}

#[tauri::command]
fn shell_resize(
    state: tauri::State<'_, Arc<ShellRegistry>>,
    shell_id: u64,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    let shells = state
        .shells
        .lock()
        .map_err(|_| "shell registry lock poisoned".to_string())?;
    let shell = shells
        .get(&shell_id)
        .ok_or_else(|| format!("shell #{shell_id} not found"))?;
    shell
        .requests
        .send(ShellRequest::Resize { cols, rows })
        .map_err(|_| format!("shell #{shell_id} input channel closed"))
}

#[tauri::command]
async fn shell_pwd(
    state: tauri::State<'_, Arc<ShellRegistry>>,
    shell_id: u64,
) -> Result<String, String> {
    let registry = Arc::clone(&state);
    run_blocking(move || shell_pwd_blocking(&registry, shell_id)).await
}

fn shell_pwd_blocking(state: &ShellRegistry, shell_id: u64) -> Result<String, String> {
    let request_tx = {
        let shells = state
            .shells
            .lock()
            .map_err(|_| "shell registry lock poisoned".to_string())?;
        let shell = shells
            .get(&shell_id)
            .ok_or_else(|| format!("shell #{shell_id} not found"))?;
        shell.requests.clone()
    };

    let (reply_tx, reply_rx) = mpsc::channel();
    request_tx
        .send(ShellRequest::ProbePwd(reply_tx))
        .map_err(|_| format!("shell #{shell_id} input channel closed"))?;
    reply_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| format!("shell #{shell_id} cwd probe timed out"))?
}

#[tauri::command]
fn shell_close(
    state: tauri::State<'_, Arc<ShellRegistry>>,
    shell_id: u64,
) -> Result<(), String> {
    shell_close_inner(&state, shell_id)
}

fn shell_close_inner(state: &ShellRegistry, shell_id: u64) -> Result<(), String> {
    let shell = state
        .shells
        .lock()
        .map_err(|_| "shell registry lock poisoned".to_string())?
        .remove(&shell_id)
        .ok_or_else(|| format!("shell #{shell_id} not found"))?;
    shell.stop.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
fn clipboard_file_paths() -> Result<Vec<String>, String> {
    clipboard_file_paths_inner()
}

#[tauri::command]
async fn authenticate_touch_id(reason: Option<String>) -> Result<bool, String> {
    let reason = reason.unwrap_or_else(|| "Unlock saved SSH credentials in Vektor".to_string());
    run_blocking(move || authenticate_touch_id_inner(&reason)).await
}

#[cfg(target_os = "macos")]
fn authenticate_touch_id_inner(reason: &str) -> Result<bool, String> {
    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::{NSError, NSString};

    #[link(name = "LocalAuthentication", kind = "framework")]
    extern "C" {}

    const LA_POLICY_DEVICE_OWNER_AUTHENTICATION: isize = 2;

    let Some(cls) = AnyClass::get(c"LAContext") else {
        return Ok(true);
    };

    let context: Retained<AnyObject> = unsafe { msg_send![cls, new] };
    let mut can_eval_error: *mut NSError = std::ptr::null_mut();
    let can_evaluate: Bool = unsafe {
        msg_send![
            &*context,
            canEvaluatePolicy: LA_POLICY_DEVICE_OWNER_AUTHENTICATION,
            error: &mut can_eval_error
        ]
    };

    if !can_evaluate.as_bool() {
        return Ok(true);
    }

    let (tx, rx) = mpsc::channel::<Result<bool, String>>();
    let reason_ns = NSString::from_str(reason);
    let block = RcBlock::new(move |success: Bool, error: *mut NSError| {
        if success.as_bool() {
            let _ = tx.send(Ok(true));
        } else if !error.is_null() {
            let description = unsafe { (*error).localizedDescription().to_string() };
            let _ = tx.send(Err(description));
        } else {
            let _ = tx.send(Ok(false));
        }
    });

    unsafe {
        let _: () = msg_send![
            &*context,
            evaluatePolicy: LA_POLICY_DEVICE_OWNER_AUTHENTICATION,
            localizedReason: &*reason_ns,
            reply: &*block
        ];
    }

    rx.recv_timeout(Duration::from_secs(120))
        .map_err(|_| "Touch ID authentication timed out".to_string())?
}

#[cfg(not(target_os = "macos"))]
fn authenticate_touch_id_inner(_reason: &str) -> Result<bool, String> {
    Ok(true)
}

#[tauri::command]
async fn keychain_load_secrets() -> Result<HostSecretMap, String> {
    run_blocking(keychain_load_secrets_inner).await
}

fn keychain_load_secrets_inner() -> Result<HostSecretMap, String> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .map_err(|error| format!("open keychain entry: {error}"))?;
    match entry.get_password() {
        Ok(raw) => serde_json::from_str(&raw)
            .map_err(|error| format!("parse keychain secrets: {error}")),
        Err(keyring::Error::NoEntry) => Ok(HashMap::new()),
        Err(error) => Err(format!("read keychain secrets: {error}")),
    }
}

#[tauri::command]
async fn keychain_save_secrets(secrets: HostSecretMap) -> Result<(), String> {
    run_blocking(move || keychain_save_secrets_inner(secrets)).await
}

fn keychain_save_secrets_inner(secrets: HostSecretMap) -> Result<(), String> {
    let cleaned = compact_secret_map(secrets);
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .map_err(|error| format!("open keychain entry: {error}"))?;
    if cleaned.is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => return Ok(()),
            Err(error) => return Err(format!("clear keychain secrets: {error}")),
        }
    }

    let serialized = serde_json::to_string(&cleaned)
        .map_err(|error| format!("serialize keychain secrets: {error}"))?;
    entry
        .set_password(&serialized)
        .map_err(|error| format!("save keychain secrets: {error}"))
}

fn compact_secret_map(secrets: HostSecretMap) -> HostSecretMap {
    secrets
        .into_iter()
        .filter(|(_, entry)| {
            !entry.password.is_empty()
                || !entry.passphrase.is_empty()
                || !entry.sudo_password.is_empty()
                || !entry.jump_password.is_empty()
                || !entry.jump_passphrase.is_empty()
        })
        .collect()
}

async fn run_blocking<T, F>(task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|error| format!("background task failed: {error}"))?
}

#[cfg(target_os = "macos")]
fn clipboard_file_paths_inner() -> Result<Vec<String>, String> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL};
    use objc2_foundation::NSURL;

    let pasteboard = NSPasteboard::generalPasteboard();
    let Some(items) = pasteboard.pasteboardItems() else {
        return Ok(Vec::new());
    };

    let file_url_type = unsafe { NSPasteboardTypeFileURL };
    let mut paths = Vec::new();
    for item in items {
        let Some(url_string) = item.stringForType(file_url_type) else {
            continue;
        };
        let Some(url) = NSURL::URLWithString(&url_string) else {
            continue;
        };
        let resolved = url.filePathURL().unwrap_or(url);
        let Some(path) = resolved.path() else {
            continue;
        };
        let path_str = path.to_string();
        if !path_str.is_empty() && !paths.contains(&path_str) {
            paths.push(path_str);
        }
    }

    Ok(paths)
}

#[cfg(not(target_os = "macos"))]
fn clipboard_file_paths_inner() -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

fn run_shell_thread(
    app: tauri::AppHandle,
    shell_id: u64,
    shells: Shells,
    config: SshConfig,
    cols: u32,
    rows: u32,
    request_rx: mpsc::Receiver<ShellRequest>,
    recent_output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
) {
    let reason = match run_shell_loop(
        &app,
        shell_id,
        config,
        cols,
        rows,
        request_rx,
        &recent_output,
        &stop,
    ) {
        Ok(()) => None,
        Err(error) => {
            let message = format!("{error:#}");
            emit_shell_output(
                &app,
                shell_id,
                &recent_output,
                &format!("\r\nshell error: {message}\r\n"),
            );
            Some(message)
        }
    };

    if let Ok(mut guard) = shells.lock() {
        guard.remove(&shell_id);
    }

    if !stop.load(Ordering::SeqCst) {
        let _ = app.emit("shell-closed", ShellClosedEvent { shell_id, reason });
    }
}

fn run_shell_loop(
    app: &tauri::AppHandle,
    shell_id: u64,
    config: SshConfig,
    cols: u32,
    rows: u32,
    request_rx: mpsc::Receiver<ShellRequest>,
    recent_output: &Arc<Mutex<String>>,
    stop: &Arc<AtomicBool>,
) -> Result<()> {
    let session = connect(&config)?;
    session.set_keepalive(true, SSH_KEEPALIVE_INTERVAL_SECS);
    let mut channel = session.channel_session().context("open shell channel")?;
    channel
        .request_pty("xterm-256color", None, Some((cols, rows, 0, 0)))
        .context("request remote PTY")?;
    channel.shell().context("start remote shell")?;
    session.set_blocking(false);

    let mut buffer = [0_u8; 8192];
    let mut pending_probe: Option<PwdProbe> = None;
    let mut last_keepalive = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        let mut had_activity = false;

        if last_keepalive.elapsed() >= Duration::from_secs(SSH_KEEPALIVE_INTERVAL_SECS as u64) {
            let _ = session.keepalive_send();
            last_keepalive = Instant::now();
        }

        match channel.read(&mut buffer) {
            Ok(0) => {
                if channel.eof() {
                    break;
                }
            }
            Ok(n) => {
                had_activity = true;
                let chunk = String::from_utf8_lossy(&buffer[..n]).to_string();
                process_shell_output(app, shell_id, recent_output, &mut pending_probe, &chunk);
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err).context("read shell output"),
        }

        while let Ok(request) = request_rx.try_recv() {
            had_activity = true;
            match request {
                ShellRequest::Input(input) => {
                    write_channel_all(&mut channel, input.as_bytes()).context("write shell input")?;
                    flush_channel(&mut channel).context("flush shell input")?;
                }
                ShellRequest::Resize { cols, rows } => {
                    let _ = channel.request_pty_size(cols.max(2), rows.max(2), None, None);
                }
                ShellRequest::ProbePwd(reply_tx) => {
                    if pending_probe.is_some() {
                        reply_tx.send(Err("shell cwd probe already running".to_string())).ok();
                        continue;
                    }

                    pending_probe = Some(PwdProbe {
                        reply: reply_tx,
                        buffer: String::new(),
                    });
                    write_channel_all(&mut channel, shell_pwd_probe_command().as_bytes())
                        .context("write shell cwd probe")?;
                    flush_channel(&mut channel).context("flush shell cwd probe")?;
                }
            }
        }

        if channel.eof() {
            break;
        }
        if !had_activity {
            thread::sleep(Duration::from_millis(8));
        }
    }

    channel.close().ok();
    Ok(())
}

fn emit_shell_output(
    app: &tauri::AppHandle,
    shell_id: u64,
    recent_output: &Arc<Mutex<String>>,
    chunk: &str,
) {
    if chunk.is_empty() {
        return;
    }

    if let Ok(mut buf) = recent_output.lock() {
        buf.push_str(chunk);
        if buf.len() > SHELL_SCROLLBACK_MAX_BYTES {
            let excess = buf.len() - SHELL_SCROLLBACK_MAX_BYTES;
            let mut cut = excess;
            while cut < buf.len() && !buf.is_char_boundary(cut) {
                cut += 1;
            }
            buf.drain(..cut);
        }
    }

    let _ = app.emit(
        "shell-output",
        ShellOutputEvent {
            shell_id,
            data: chunk.to_string(),
        },
    );
}

struct PwdProbe {
    reply: mpsc::Sender<Result<String, String>>,
    buffer: String,
}

fn shell_pwd_probe_command() -> String {
    "printf '\\036RF_PWD_BEGIN\\037'; pwd; printf '\\036RF_PWD_END\\037'\n".to_string()
}

fn process_shell_output(
    app: &tauri::AppHandle,
    shell_id: u64,
    recent_output: &Arc<Mutex<String>>,
    pending_probe: &mut Option<PwdProbe>,
    chunk: &str,
) {
    let Some(probe) = pending_probe.as_mut() else {
        emit_shell_output(app, shell_id, recent_output, chunk);
        return;
    };

    probe.buffer.push_str(chunk);
    let begin_marker = "\u{1e}RF_PWD_BEGIN\u{1f}";
    let end_marker = "\u{1e}RF_PWD_END\u{1f}";

    let Some(begin_index) = probe.buffer.find(begin_marker) else {
        return;
    };
    let content_start = begin_index + begin_marker.len();
    let Some(end_offset) = probe.buffer[content_start..].find(end_marker) else {
        return;
    };
    let content_end = content_start + end_offset;
    let pwd = probe.buffer[content_start..content_end]
        .trim_matches(|ch| ch == '\r' || ch == '\n')
        .to_string();
    let trailing = probe.buffer[(content_end + end_marker.len())..].to_string();

    probe.reply.send(Ok(pwd)).ok();
    *pending_probe = None;

    if !trailing.is_empty() {
        emit_shell_output(app, shell_id, recent_output, &trailing);
    }
}

fn write_channel_all(channel: &mut ssh2::Channel, mut bytes: &[u8]) -> Result<()> {
    while !bytes.is_empty() {
        match std::io::Write::write(channel, bytes) {
            Ok(0) => {
                if channel.eof() {
                    bail!("remote shell channel closed while writing");
                }
                thread::sleep(Duration::from_millis(10));
            }
            Ok(n) => bytes = &bytes[n..],
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err).context("write remote shell channel"),
        }
    }

    Ok(())
}

fn flush_channel(channel: &mut ssh2::Channel) -> Result<()> {
    loop {
        match std::io::Write::flush(channel) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err).context("flush remote shell channel"),
        }
    }
}

fn decide_resume_action(total_bytes: u64, existing_bytes: Option<u64>) -> ResumeAction {
    match existing_bytes {
        Some(existing) if existing == total_bytes => ResumeAction::Skip,
        Some(existing) if existing < total_bytes => ResumeAction::ResumeFrom(existing),
        _ => ResumeAction::StartOver,
    }
}

fn decide_download_action(
    total_bytes: u64,
    final_bytes: Option<u64>,
    part_bytes: Option<u64>,
) -> DownloadAction {
    if final_bytes == Some(total_bytes) {
        return DownloadAction::SkipExisting;
    }

    match part_bytes {
        Some(existing) if existing == total_bytes => DownloadAction::FinalizePart,
        Some(existing) if existing < total_bytes => DownloadAction::ResumeFrom(existing),
        _ => DownloadAction::StartOver,
    }
}

fn transfer_mode_from_resume_action(action: ResumeAction) -> TransferMode {
    match action {
        ResumeAction::StartOver => TransferMode::Fresh,
        ResumeAction::ResumeFrom(_) => TransferMode::Resumed,
        ResumeAction::Skip => TransferMode::Skipped,
    }
}

fn transfer_mode_from_download_action(action: DownloadAction) -> TransferMode {
    match action {
        DownloadAction::StartOver => TransferMode::Fresh,
        DownloadAction::ResumeFrom(_) | DownloadAction::FinalizePart => TransferMode::Resumed,
        DownloadAction::SkipExisting => TransferMode::Skipped,
    }
}

fn remote_file_size_if_exists(sftp: &ssh2::Sftp, remote: &Path) -> Result<Option<u64>> {
    match sftp.stat(remote) {
        Ok(stat) => Ok(stat.size),
        Err(error) if is_remote_not_found_error(&error) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn local_file_size_if_exists(path: &Path) -> Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(metadata) => Ok(Some(metadata.len())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn open_remote_file_for_overwrite(sftp: &ssh2::Sftp, remote: &Path) -> Result<ssh2::File> {
    sftp.open_mode(
        remote,
        OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE,
        0o644,
        OpenType::File,
    )
    .map_err(Into::into)
}

fn open_remote_file_for_resume(sftp: &ssh2::Sftp, remote: &Path) -> Result<ssh2::File> {
    sftp.open_mode(
        remote,
        OpenFlags::WRITE | OpenFlags::CREATE,
        0o644,
        OpenType::File,
    )
    .map_err(Into::into)
}

fn download_part_path(local: &Path) -> PathBuf {
    let file_name = local.file_name().unwrap_or_else(|| local.as_os_str());
    let mut part_name = file_name.to_os_string();
    part_name.push(".cyberv.part");
    local.with_file_name(part_name)
}

fn replace_local_file(src: &Path, dst: &Path) -> Result<()> {
    if dst.exists() {
        fs::remove_file(dst).with_context(|| format!("remove {}", dst.display()))?;
    }
    fs::rename(src, dst).with_context(|| format!("rename {} -> {}", src.display(), dst.display()))
}

fn is_remote_not_found_error(error: &ssh2::Error) -> bool {
    matches!(error.code(), ErrorCode::SFTP(2) | ErrorCode::SFTP(10))
}

fn connect(config: &SshConfig) -> Result<Session> {
    if let Some(jump) = &config.jump {
        return connect_via_jump(config, jump);
    }

    connect_direct(config)
}

fn connect_direct(config: &SshConfig) -> Result<Session> {
    validate_config(config)?;

    let addr = format!("{}:{}", config.host, config.port);
    let tcp = TcpStream::connect(&addr).with_context(|| format!("connect to {addr}"))?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(Duration::from_secs(45)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(45)))?;

    let mut session = Session::new().context("create SSH session")?;
    session.set_tcp_stream(tcp);
    session.handshake().context("SSH handshake")?;
    verify_host_key(&session, config.host_key_sha256.as_deref())?;
    authenticate(&session, config)?;

    if !session.authenticated() {
        bail!("SSH authentication failed");
    }

    session.set_keepalive(true, SSH_KEEPALIVE_INTERVAL_SECS);
    Ok(session)
}

fn connect_jump_direct(config: &JumpConfig) -> Result<Session> {
    let direct = SshConfig {
        host: config.host.clone(),
        port: config.port,
        user: config.user.clone(),
        password: config.password.clone(),
        key: config.key.clone(),
        passphrase: config.passphrase.clone(),
        host_key_sha256: config.host_key_sha256.clone(),
        jump: None,
    };
    connect_direct(&direct)
}

#[cfg(unix)]
fn connect_via_jump(config: &SshConfig, jump: &JumpConfig) -> Result<Session> {
    validate_config(config)?;

    let jump_session = connect_jump_direct(jump)?;
    jump_session.set_keepalive(true, SSH_KEEPALIVE_INTERVAL_SECS);
    let jump_channel = jump_session
        .channel_direct_tcpip(&config.host, config.port, None)
        .with_context(|| format!("open direct tcpip {}:{} via jump host", config.host, config.port))?;
    jump_session.set_blocking(false);
    let (session_stream, bridge_stream) =
        UnixStream::pair().context("create local unix stream pair for jump bridge")?;

    spawn_jump_bridge(jump_session, jump_channel, bridge_stream);

    let mut session = Session::new().context("create SSH session")?;
    session.set_tcp_stream(session_stream);
    session.handshake().context("SSH handshake through jump host")?;
    verify_host_key(&session, config.host_key_sha256.as_deref())?;
    authenticate(&session, config)?;

    if !session.authenticated() {
        bail!("SSH authentication failed");
    }

    session.set_keepalive(true, SSH_KEEPALIVE_INTERVAL_SECS);
    Ok(session)
}

#[cfg(not(unix))]
fn connect_via_jump(_config: &SshConfig, _jump: &JumpConfig) -> Result<Session> {
    bail!("jump host support is only implemented for unix platforms")
}

#[cfg(unix)]
fn spawn_jump_bridge(jump_session: Session, channel: ssh2::Channel, stream: UnixStream) {
    thread::spawn(move || {
        run_jump_bridge_loop(jump_session, channel, stream);
    });
}

#[cfg(unix)]
fn run_jump_bridge_loop(jump_session: Session, mut channel: ssh2::Channel, mut stream: UnixStream) {
    let _ = stream.set_nonblocking(true);
    let mut local_closed = false;
    let mut local_buffer = vec![0_u8; JUMP_BRIDGE_BUFFER_SIZE];
    let mut remote_buffer = vec![0_u8; JUMP_BRIDGE_BUFFER_SIZE];
    let mut idle_spins: u32 = 0;
    let mut last_keepalive = Instant::now();

    loop {
        let mut progressed = false;

        if last_keepalive.elapsed() >= Duration::from_secs(SSH_KEEPALIVE_INTERVAL_SECS as u64) {
            let _ = jump_session.keepalive_send();
            last_keepalive = Instant::now();
        }

        if !local_closed {
            match stream.read(&mut local_buffer) {
                Ok(0) => {
                    local_closed = true;
                    let _ = channel.send_eof();
                    progressed = true;
                }
                Ok(n) => {
                    if write_channel_all_nonblocking(&mut channel, &local_buffer[..n]).is_err() {
                        break;
                    }
                    progressed = true;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => {
                    local_closed = true;
                    let _ = channel.send_eof();
                }
            }
        }

        match channel.read(&mut remote_buffer) {
            Ok(0) => {
                if channel.eof() {
                    break;
                }
            }
            Ok(n) => {
                if write_stream_all_nonblocking(&mut stream, &remote_buffer[..n]).is_err() {
                    break;
                }
                progressed = true;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => break,
        }

        if local_closed && channel.eof() {
            break;
        }

        if progressed {
            idle_spins = 0;
        } else {
            idle_spins = idle_spins.saturating_add(1);
            adaptive_bridge_backoff(idle_spins);
        }
    }

    let _ = channel.close();
    let _ = stream.shutdown(Shutdown::Both);
}

#[cfg(unix)]
fn adaptive_bridge_backoff(idle_spins: u32) {
    match idle_spins {
        0..=4 => thread::yield_now(),
        5..=16 => thread::sleep(Duration::from_micros(150)),
        17..=40 => thread::sleep(Duration::from_millis(1)),
        _ => thread::sleep(Duration::from_millis(6)),
    }
}

#[cfg(unix)]
fn write_channel_all_nonblocking(channel: &mut ssh2::Channel, mut bytes: &[u8]) -> Result<()> {
    let mut spins: u32 = 0;
    while !bytes.is_empty() {
        match std::io::Write::write(channel, bytes) {
            Ok(0) => {
                if channel.eof() {
                    bail!("jump channel closed while writing");
                }
                spins = spins.saturating_add(1);
                adaptive_bridge_backoff(spins);
            }
            Ok(n) => {
                bytes = &bytes[n..];
                spins = 0;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                spins = spins.saturating_add(1);
                adaptive_bridge_backoff(spins);
            }
            Err(error) => return Err(error).context("write to jump channel"),
        }
    }

    Ok(())
}

#[cfg(unix)]
fn write_stream_all_nonblocking(stream: &mut UnixStream, mut bytes: &[u8]) -> Result<()> {
    let mut spins: u32 = 0;
    while !bytes.is_empty() {
        match std::io::Write::write(stream, bytes) {
            Ok(0) => bail!("local jump bridge socket closed while writing"),
            Ok(n) => {
                bytes = &bytes[n..];
                spins = 0;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                spins = spins.saturating_add(1);
                adaptive_bridge_backoff(spins);
            }
            Err(error) => return Err(error).context("write to local jump bridge socket"),
        }
    }

    Ok(())
}

fn validate_config(config: &SshConfig) -> Result<()> {
    if config.host.trim().is_empty() {
        bail!("host is required");
    }
    if config.user.trim().is_empty() {
        bail!("user is required");
    }
    if let Some(jump) = &config.jump {
        if jump.host.trim().is_empty() {
            bail!("jump host is required");
        }
        if jump.user.trim().is_empty() {
            bail!("jump user is required");
        }
    }
    Ok(())
}

fn verify_host_key(session: &Session, expected: Option<&str>) -> Result<()> {
    let actual = host_key_sha256(session)?;
    if let Some(expected) = expected {
        if normalize_fingerprint(expected) != normalize_fingerprint(&actual) {
            bail!("host key mismatch: expected {expected}, got {actual}");
        }
    }

    Ok(())
}

fn host_key_sha256(session: &Session) -> Result<String> {
    let (host_key, _) = session
        .host_key()
        .ok_or_else(|| anyhow!("remote host did not provide a host key"))?;
    let digest = Sha256::digest(host_key);
    Ok(format!("SHA256:{}", STANDARD_NO_PAD.encode(digest)))
}

fn normalize_fingerprint(value: &str) -> String {
    let value = value.trim();
    if let Some(prefix) = value.get(..7) {
        if prefix.eq_ignore_ascii_case("SHA256:") {
            return value[7..].to_string();
        }
    }

    value.to_string()
}

fn authenticate(session: &Session, config: &SshConfig) -> Result<()> {
    if let Some(key) = config
        .key
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        let key = expand_home(key);
        session
            .userauth_pubkey_file(&config.user, None, &key, config.passphrase.as_deref())
            .with_context(|| format!("authenticate {} with key {}", config.user, key.display()))?;
        return Ok(());
    }

    if let Some(password) = config
        .password
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        session
            .userauth_password(&config.user, password)
            .with_context(|| format!("authenticate {} with password", config.user))?;
        return Ok(());
    }

    if session.userauth_agent(&config.user).is_ok() {
        return Ok(());
    }

    for key in default_private_keys() {
        if !key.exists() {
            continue;
        }

        if session
            .userauth_pubkey_file(&config.user, None, &key, config.passphrase.as_deref())
            .is_ok()
        {
            return Ok(());
        }
    }

    bail!("authentication failed; provide password, key path, or ssh-agent identity")
}

fn default_private_keys() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };

    ["id_ed25519", "id_ecdsa", "id_rsa", "id_dsa"]
        .into_iter()
        .map(|name| home.join(".ssh").join(name))
        .collect()
}

fn expand_home(path: &str) -> PathBuf {
    let path = path.trim();
    if path == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from(path));
    }

    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }

    PathBuf::from(path)
}

fn join_remote_path(remote_dir: &str, file_name: &str) -> String {
    let remote_dir = remote_dir.trim_end_matches('/');
    if remote_dir.is_empty() {
        format!("/{file_name}")
    } else {
        format!("{remote_dir}/{file_name}")
    }
}

fn remote_entry(path: PathBuf, stat: FileStat) -> Option<RemoteEntry> {
    let name = path.file_name()?.to_str()?.to_string();
    if name == "." || name == ".." {
        return None;
    }

    Some(RemoteEntry {
        name,
        path: path.display().to_string(),
        size: stat.size,
        is_dir: is_dir(&stat),
        perm: stat.perm,
    })
}

fn is_dir(stat: &FileStat) -> bool {
    const S_IFMT: u32 = 0o170000;
    const S_IFDIR: u32 = 0o040000;
    stat.perm
        .map(|perm| perm & S_IFMT == S_IFDIR)
        .unwrap_or(false)
}

fn format_error(error: impl std::fmt::Display) -> String {
    format!("{error:#}")
}

#[cfg(unix)]
fn control_socket_path() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(KEYCHAIN_SERVICE)
        .join("control.sock")
}

#[cfg(unix)]
fn start_control_socket_server(app: tauri::AppHandle, registry: Arc<ShellRegistry>) {
    let socket_path = control_socket_path();
    if let Some(parent) = socket_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::remove_file(&socket_path);

    let listener = match UnixListener::bind(&socket_path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("control socket bind failed at {}: {error}", socket_path.display());
            return;
        }
    };
    let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                continue;
            };
            let app = app.clone();
            let registry = Arc::clone(&registry);
            thread::spawn(move || {
                handle_control_connection(stream, &app, &registry);
            });
        }
    });
}

#[cfg(unix)]
fn handle_control_connection(
    stream: UnixStream,
    app: &tauri::AppHandle,
    registry: &ShellRegistry,
) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let reader = BufReader::new(stream);

    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<Value>(&line) {
            Ok(payload) => match handle_control_request(app, registry, payload) {
                Ok(data) => json!({ "ok": true, "data": data }),
                Err(error) => json!({ "ok": false, "error": error }),
            },
            Err(error) => json!({ "ok": false, "error": format!("invalid json: {error}") }),
        };

        if let Ok(serialized) = serde_json::to_string(&response) {
            let _ = writeln!(writer, "{serialized}");
            let _ = writer.flush();
        }
    }
}

#[cfg(unix)]
fn handle_control_request(
    app: &tauri::AppHandle,
    registry: &ShellRegistry,
    payload: Value,
) -> Result<Value, String> {
    let method = payload
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing method".to_string())?;
    let params = payload.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "status" => {
            let count = registry
                .shells
                .lock()
                .map_err(|_| "shell registry lock poisoned".to_string())?
                .len();
            let active = registry.active_shell_id.load(Ordering::SeqCst);
            Ok(json!({
                "aiControlEnabled": registry.ai_control_enabled.load(Ordering::SeqCst),
                "activeShellId": if active == 0 { Value::Null } else { json!(active) },
                "sessionCount": count,
            }))
        }
        "list_sessions" => {
            let active = registry.active_shell_id.load(Ordering::SeqCst);
            let shells = registry
                .shells
                .lock()
                .map_err(|_| "shell registry lock poisoned".to_string())?;
            let mut items: Vec<Value> = shells
                .iter()
                .map(|(id, handle)| {
                    json!({
                        "shellId": id,
                        "title": handle.title,
                        "user": handle.config.user,
                        "host": handle.config.host,
                        "port": handle.config.port,
                        "viaJump": handle.config.jump.as_ref().map(|j| format!("{}@{}:{}", j.user, j.host, j.port)),
                        "active": *id == active,
                    })
                })
                .collect();
            items.sort_by_key(|item| item.get("shellId").and_then(Value::as_u64).unwrap_or(0));
            Ok(json!({
                "aiControlEnabled": registry.ai_control_enabled.load(Ordering::SeqCst),
                "sessions": items,
            }))
        }
        "read_terminal" => {
            require_ai_control(registry)?;
            let shell_id = resolve_target_shell_id(registry, &params)?;
            let max_lines = params
                .get("lines")
                .and_then(Value::as_u64)
                .unwrap_or(80)
                .clamp(1, 500) as usize;
            let (title, raw) = {
                let shells = registry
                    .shells
                    .lock()
                    .map_err(|_| "shell registry lock poisoned".to_string())?;
                let shell = shells
                    .get(&shell_id)
                    .ok_or_else(|| format!("shell #{shell_id} not found"))?;
                let output = shell
                    .recent_output
                    .lock()
                    .map_err(|_| "shell output lock poisoned".to_string())?
                    .clone();
                (shell.title.clone(), output)
            };
            let cleaned = tail_lines(&strip_ansi_basic(&raw), max_lines);
            Ok(json!({
                "shellId": shell_id,
                "title": title,
                "output": cleaned,
            }))
        }
        "send_input" => {
            require_ai_control(registry)?;
            let shell_id = resolve_target_shell_id(registry, &params)?;
            let input = params
                .get("input")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing input".to_string())?
                .to_string();
            shell_write_inner(registry, shell_id, input)?;
            Ok(json!({ "shellId": shell_id, "sent": true }))
        }
        "run_command" => {
            require_ai_control(registry)?;
            let shell_id = resolve_target_shell_id(registry, &params)?;
            let command = params
                .get("command")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing command".to_string())?;
            let timeout_ms = params
                .get("timeoutMs")
                .and_then(Value::as_u64)
                .unwrap_or(5_000)
                .clamp(500, 60_000);

            let recent_output = {
                let shells = registry
                    .shells
                    .lock()
                    .map_err(|_| "shell registry lock poisoned".to_string())?;
                let shell = shells
                    .get(&shell_id)
                    .ok_or_else(|| format!("shell #{shell_id} not found"))?;
                Arc::clone(&shell.recent_output)
            };

            let before_snapshot = recent_output
                .lock()
                .map_err(|_| "shell output lock poisoned".to_string())?
                .clone();

            shell_write_inner(registry, shell_id, format!("{command}\r"))?;

            let started = Instant::now();
            let mut last_change = started;
            let mut last_len = before_snapshot.len();
            let mut saw_output = false;

            while started.elapsed() < Duration::from_millis(timeout_ms) {
                thread::sleep(Duration::from_millis(80));
                let current_len = recent_output.lock().map(|buf| buf.len()).unwrap_or(last_len);
                if current_len != last_len {
                    last_len = current_len;
                    last_change = Instant::now();
                    saw_output = true;
                } else if saw_output && last_change.elapsed() >= Duration::from_millis(450) {
                    break;
                }
            }

            let after_snapshot = recent_output
                .lock()
                .map_err(|_| "shell output lock poisoned".to_string())?
                .clone();
            let delta = extract_output_delta(&before_snapshot, &after_snapshot);
            Ok(json!({
                "shellId": shell_id,
                "command": command,
                "output": strip_ansi_basic(&delta),
            }))
        }
        "upload_file" => {
            require_ai_control(registry)?;
            let shell_id = resolve_target_shell_id(registry, &params)?;
            let local_path = params
                .get("localPath")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing localPath".to_string())?
                .to_string();
            let remote_dir = match params.get("remoteDir").and_then(Value::as_str) {
                Some(dir) if !dir.trim().is_empty() => dir.to_string(),
                _ => shell_pwd_blocking(registry, shell_id)?,
            };
            let config = get_shell_config(registry, shell_id)?;
            let results = sftp_upload_paths_inner(app, config, vec![local_path], remote_dir)?;
            serde_json::to_value(results).map_err(|e| e.to_string())
        }
        "download_file" => {
            require_ai_control(registry)?;
            let shell_id = resolve_target_shell_id(registry, &params)?;
            let remote_path = params
                .get("remotePath")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing remotePath".to_string())?
                .to_string();
            let local_dir = params
                .get("localDir")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
                .unwrap_or("~/Downloads")
                .to_string();
            let config = get_shell_config(registry, shell_id)?;
            let result = sftp_download_path_inner(app, config, remote_path, local_dir)?;
            serde_json::to_value(result).map_err(|e| e.to_string())
        }
        _ => Err(format!("unknown control method: {method}")),
    }
}

#[cfg(unix)]
fn require_ai_control(registry: &ShellRegistry) -> Result<(), String> {
    if !registry.ai_control_enabled.load(Ordering::SeqCst) {
        return Err(
            "AI control is currently OFF in Vektor. Click the 'AI Off' button in the top-right corner of Vektor to enable it."
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(unix)]
fn resolve_target_shell_id(registry: &ShellRegistry, params: &Value) -> Result<u64, String> {
    if let Some(id) = params.get("shellId").and_then(Value::as_u64) {
        return Ok(id);
    }
    let active = registry.active_shell_id.load(Ordering::SeqCst);
    let shells = registry
        .shells
        .lock()
        .map_err(|_| "shell registry lock poisoned".to_string())?;
    if active != 0 && shells.contains_key(&active) {
        return Ok(active);
    }
    shells
        .keys()
        .next()
        .copied()
        .ok_or_else(|| "no open SSH session in Vektor".to_string())
}

#[cfg(unix)]
fn get_shell_config(registry: &ShellRegistry, shell_id: u64) -> Result<SshConfig, String> {
    let shells = registry
        .shells
        .lock()
        .map_err(|_| "shell registry lock poisoned".to_string())?;
    shells
        .get(&shell_id)
        .map(|handle| handle.config.clone())
        .ok_or_else(|| format!("shell #{shell_id} not found"))
}

fn strip_ansi_basic(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else if ch != '\r' {
            out.push(ch);
        }
    }
    out
}

fn tail_lines(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

fn extract_output_delta(before: &str, after: &str) -> String {
    if let Some(rest) = after.strip_prefix(before) {
        return rest.to_string();
    }
    if after.len() > before.len() {
        let mut idx = before.len();
        while idx < after.len() && !after.is_char_boundary(idx) {
            idx += 1;
        }
        return after[idx..].to_string();
    }
    after.to_string()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct McpClientStatus {
    id: String,
    name: String,
    config_path: String,
    configured: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct McpSetupInfo {
    binary_path: String,
    socket_path: String,
    json_snippet: String,
    toml_snippet: String,
    clients: Vec<McpClientStatus>,
}

fn current_binary_path_string() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.to_str().map(ToString::to_string))
        .unwrap_or_else(|| "/Applications/Vektor.app/Contents/MacOS/Vektor".to_string())
}

fn mcp_client_config_path(client: &str) -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "cannot resolve home directory".to_string())?;
    match client {
        "antigravity" => Ok(home.join(".gemini").join("config").join("mcp_config.json")),
        "codex" => Ok(home.join(".codex").join("config.toml")),
        "claude" => Ok(home
            .join("Library")
            .join("Application Support")
            .join("Claude")
            .join("claude_desktop_config.json")),
        "cursor" => Ok(home.join(".cursor").join("mcp.json")),
        _ => Err(format!("unsupported MCP client: {client}")),
    }
}

fn is_mcp_client_configured(client: &str, path: &Path, binary_path: &str) -> bool {
    let Ok(content) = fs::read_to_string(path) else {
        return false;
    };
    if client == "codex" {
        return content.contains("[mcp_servers.vektor]") && content.contains(binary_path);
    }
    let Ok(parsed) = serde_json::from_str::<Value>(&content) else {
        return false;
    };
    parsed
        .get("mcpServers")
        .and_then(|servers| servers.get("vektor"))
        .and_then(|entry| entry.get("command"))
        .and_then(Value::as_str)
        .map(|cmd| cmd == binary_path)
        .unwrap_or(false)
}

fn build_mcp_json_snippet(binary_path: &str) -> String {
    serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "vektor": {
                "command": binary_path,
                "args": ["--mcp"]
            }
        }
    }))
    .unwrap_or_default()
}

fn build_mcp_toml_snippet(binary_path: &str) -> String {
    let escaped = binary_path.replace('\\', "\\\\").replace('"', "\\\"");
    format!("[mcp_servers.vektor]\ncommand = \"{escaped}\"\nargs = [\"--mcp\"]")
}

fn patch_json_mcp_config(existing: Option<&str>, binary_path: &str) -> Result<String, String> {
    let mut root: Value = match existing {
        Some(text) if !text.trim().is_empty() => {
            serde_json::from_str(text).map_err(|error| format!("parse existing JSON config: {error}"))?
        }
        _ => json!({}),
    };

    if !root.is_object() {
        root = json!({});
    }
    let obj = root
        .as_object_mut()
        .ok_or_else(|| "root JSON config is not an object".to_string())?;
    let servers = obj
        .entry("mcpServers".to_string())
        .or_insert_with(|| json!({}));
    if !servers.is_object() {
        *servers = json!({});
    }
    if let Some(map) = servers.as_object_mut() {
        map.remove("cyberv-shell");
        map.insert(
            "vektor".to_string(),
            json!({
                "command": binary_path,
                "args": ["--mcp"]
            }),
        );
    }

    serde_json::to_string_pretty(&root).map_err(|error| format!("serialize JSON config: {error}"))
}

fn remove_toml_section(content: &str, section_header: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut skipping = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if trimmed == section_header {
                skipping = true;
                continue;
            }
            if skipping {
                skipping = false;
            }
        }
        if !skipping {
            out.push(line);
        }
    }
    out.join("\n").trim_end().to_string()
}

fn patch_codex_toml_mcp_config(existing: Option<&str>, binary_path: &str) -> String {
    let cleaned = existing.unwrap_or("");
    let cleaned = remove_toml_section(cleaned, "[mcp_servers.cyberv-shell]");
    let cleaned = remove_toml_section(&cleaned, "[mcp_servers.vektor]");
    let snippet = build_mcp_toml_snippet(binary_path);
    if cleaned.trim().is_empty() {
        format!("{snippet}\n")
    } else {
        format!("{cleaned}\n\n{snippet}\n")
    }
}

#[tauri::command]
fn get_mcp_setup_info() -> Result<McpSetupInfo, String> {
    let binary_path = current_binary_path_string();
    #[cfg(unix)]
    let socket_path = control_socket_path().display().to_string();
    #[cfg(not(unix))]
    let socket_path = String::new();

    let definitions = [
        ("antigravity", "Antigravity"),
        ("codex", "Codex"),
        ("claude", "Claude Desktop"),
        ("cursor", "Cursor"),
    ];

    let mut clients = Vec::new();
    for (id, name) in definitions {
        if let Ok(path) = mcp_client_config_path(id) {
            let configured = is_mcp_client_configured(id, &path, &binary_path);
            clients.push(McpClientStatus {
                id: id.to_string(),
                name: name.to_string(),
                config_path: path.display().to_string(),
                configured,
            });
        }
    }

    Ok(McpSetupInfo {
        json_snippet: build_mcp_json_snippet(&binary_path),
        toml_snippet: build_mcp_toml_snippet(&binary_path),
        binary_path,
        socket_path,
        clients,
    })
}

#[tauri::command]
fn install_mcp_client(client: String) -> Result<McpSetupInfo, String> {
    let binary_path = current_binary_path_string();
    let path = mcp_client_config_path(&client)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create config directory {}: {error}", parent.display()))?;
    }
    let existing = fs::read_to_string(&path).ok();
    let updated = if client == "codex" {
        patch_codex_toml_mcp_config(existing.as_deref(), &binary_path)
    } else {
        format!("{}\n", patch_json_mcp_config(existing.as_deref(), &binary_path)?)
    };
    fs::write(&path, updated)
        .map_err(|error| format!("write {}: {error}", path.display()))?;

    get_mcp_setup_info()
}

fn mcp_tools_schema() -> Value {
    json!([
        {
            "name": "vektor_list_sessions",
            "description": "List all currently open SSH sessions in Vektor and whether AI control is enabled.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        },
        {
            "name": "vektor_read_terminal",
            "description": "Read recent terminal output from an open Vektor SSH session (defaults to the active session). Requires AI control enabled in Vektor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "shellId": {
                        "type": "integer",
                        "description": "Optional shellId from vektor_list_sessions. Defaults to the active session."
                    },
                    "lines": {
                        "type": "integer",
                        "description": "Number of recent lines to return (1-500, default 80)."
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "vektor_run_command",
            "description": "Execute a command in the live interactive Vektor terminal so the user sees it in real time, then return the captured output. Requires AI control enabled in Vektor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "The shell command to run (newline is added automatically)."
                    },
                    "shellId": {
                        "type": "integer",
                        "description": "Optional shellId. Defaults to the active session."
                    },
                    "timeoutMs": {
                        "type": "integer",
                        "description": "Max time in ms to wait for output to settle (500-60000, default 5000)."
                    }
                },
                "required": ["command"],
                "additionalProperties": false
            }
        },
        {
            "name": "vektor_send_input",
            "description": "Send raw input characters (e.g. '\\u0003' for Ctrl+C, 'y\\r', interactive prompts) to a live Vektor session. Requires AI control enabled in Vektor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": {
                        "type": "string",
                        "description": "Raw characters to write to the remote PTY."
                    },
                    "shellId": {
                        "type": "integer",
                        "description": "Optional shellId. Defaults to the active session."
                    }
                },
                "required": ["input"],
                "additionalProperties": false
            }
        },
        {
            "name": "vektor_upload_file",
            "description": "Upload a local file to the remote host using the session's existing SSH/jump config and high-speed SFTP. Requires AI control enabled in Vektor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "localPath": {
                        "type": "string",
                        "description": "Absolute local file path on macOS."
                    },
                    "remoteDir": {
                        "type": "string",
                        "description": "Optional remote destination directory. Defaults to the session's current pwd."
                    },
                    "shellId": {
                        "type": "integer",
                        "description": "Optional shellId. Defaults to the active session."
                    }
                },
                "required": ["localPath"],
                "additionalProperties": false
            }
        },
        {
            "name": "vektor_download_file",
            "description": "Download a remote file to macOS using the session's existing SSH/jump config and high-speed SFTP. Requires AI control enabled in Vektor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "remotePath": {
                        "type": "string",
                        "description": "Absolute remote file path."
                    },
                    "localDir": {
                        "type": "string",
                        "description": "Optional local directory (defaults to ~/Downloads)."
                    },
                    "shellId": {
                        "type": "integer",
                        "description": "Optional shellId. Defaults to the active session."
                    }
                },
                "required": ["remotePath"],
                "additionalProperties": false
            }
        }
    ])
}

fn map_mcp_tool_to_control_method(tool_name: &str) -> Option<&'static str> {
    match tool_name {
        "vektor_list_sessions" | "cyberv_list_sessions" => Some("list_sessions"),
        "vektor_read_terminal" | "cyberv_read_terminal" => Some("read_terminal"),
        "vektor_run_command" | "cyberv_run_command" => Some("run_command"),
        "vektor_send_input" | "cyberv_send_input" => Some("send_input"),
        "vektor_upload_file" | "cyberv_upload_file" => Some("upload_file"),
        "vektor_download_file" | "cyberv_download_file" => Some("download_file"),
        _ => None,
    }
}

#[cfg(unix)]
fn call_local_control_socket(method: &str, params: Value) -> Result<Value, String> {
    let socket_path = control_socket_path();
    let mut stream = UnixStream::connect(&socket_path).map_err(|_| {
        format!(
            "Vektor is not running or control socket is unavailable ({}). Open Vektor first.",
            socket_path.display()
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(65)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let request = serde_json::to_string(&json!({
        "method": method,
        "params": params,
    }))
    .map_err(|error| format!("serialize control request: {error}"))?;
    writeln!(stream, "{request}").map_err(|error| format!("write control socket: {error}"))?;
    stream.flush().map_err(|error| format!("flush control socket: {error}"))?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .map_err(|error| format!("read control socket: {error}"))?;
    if n == 0 {
        return Err("Vektor closed the control connection unexpectedly".to_string());
    }

    let parsed: Value = serde_json::from_str(line.trim())
        .map_err(|error| format!("invalid response from Vektor: {error}"))?;
    if parsed.get("ok").and_then(Value::as_bool) != Some(true) {
        let message = parsed
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Vektor control request failed");
        return Err(message.to_string());
    }

    Ok(parsed.get("data").cloned().unwrap_or(Value::Null))
}

#[cfg(not(unix))]
fn call_local_control_socket(_method: &str, _params: Value) -> Result<Value, String> {
    Err("MCP local control socket is only supported on Unix platforms".to_string())
}

fn run_mcp_stdio_server() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        let response = match method {
            "initialize" => {
                let protocol_version = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or("2024-11-05");
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": protocol_version,
                        "capabilities": { "tools": {} },
                        "serverInfo": {
                            "name": "vektor-mcp",
                            "version": "0.2.0"
                        }
                    }
                }))
            }
            "notifications/initialized" => None,
            "ping" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            })),
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": mcp_tools_schema()
                }
            })),
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let tool_args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let result = match map_mcp_tool_to_control_method(tool_name) {
                    Some(control_method) => match call_local_control_socket(control_method, tool_args) {
                        Ok(data) => json!({
                            "content": [{
                                "type": "text",
                                "text": serde_json::to_string_pretty(&data).unwrap_or_else(|_| data.to_string())
                            }],
                            "isError": false
                        }),
                        Err(error) => json!({
                            "content": [{
                                "type": "text",
                                "text": error
                            }],
                            "isError": true
                        }),
                    },
                    None => json!({
                        "content": [{
                            "type": "text",
                            "text": format!("Unknown tool: {tool_name}")
                        }],
                        "isError": true
                    }),
                };
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": result
                }))
            }
            _ => id.map(|req_id| {
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "error": {
                        "code": -32601,
                        "message": format!("Method not found: {method}")
                    }
                })
            }),
        };

        if let Some(resp) = response {
            if let Ok(serialized) = serde_json::to_string(&resp) {
                let _ = writeln!(out, "{serialized}");
                let _ = out.flush();
            }
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateInfo {
    version: String,
    current_version: String,
    notes: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProgressEvent {
    downloaded: usize,
    total: Option<u64>,
}

#[tauri::command]
async fn check_app_update(app: tauri::AppHandle) -> Result<Option<UpdateInfo>, String> {
    let updater = app
        .updater_builder()
        .build()
        .map_err(|error| format!("init updater: {error}"))?;
    let update = updater
        .check()
        .await
        .map_err(|error| format!("check update: {error}"))?;
    Ok(update.map(|item| UpdateInfo {
        version: item.version.clone(),
        current_version: item.current_version.clone(),
        notes: item.body.clone().unwrap_or_default(),
    }))
}

#[tauri::command]
async fn install_app_update(app: tauri::AppHandle) -> Result<(), String> {
    let updater = app
        .updater_builder()
        .build()
        .map_err(|error| format!("init updater: {error}"))?;
    let Some(update) = updater
        .check()
        .await
        .map_err(|error| format!("check update: {error}"))?
    else {
        return Err("Vektor is already up to date".to_string());
    };

    let progress_app = app.clone();
    let mut downloaded: usize = 0;
    update
        .download_and_install(
            move |chunk_length, content_length| {
                downloaded = downloaded.saturating_add(chunk_length);
                let _ = progress_app.emit(
                    "update-progress",
                    UpdateProgressEvent {
                        downloaded,
                        total: content_length,
                    },
                );
            },
            || {},
        )
        .await
        .map_err(|error| format!("install update: {error}"))?;

    app.restart();
}

fn main() {
    if std::env::args().any(|arg| arg == "--mcp") {
        run_mcp_stdio_server();
        return;
    }

    let registry = Arc::new(ShellRegistry::default());
    let setup_registry = Arc::clone(&registry);

    tauri::Builder::default()
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(registry)
        .setup(move |app| {
            #[cfg(unix)]
            start_control_socket_server(app.handle().clone(), Arc::clone(&setup_registry));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            connect_test,
            exec_remote,
            sftp_list,
            sftp_upload_paths,
            sftp_upload_blobs,
            sftp_download_path,
            shell_open,
            shell_set_active,
            shell_write,
            shell_resize,
            shell_pwd,
            shell_close,
            get_ai_control_enabled,
            set_ai_control_enabled,
            get_mcp_setup_info,
            install_mcp_client,
            check_app_update,
            install_app_update,
            clipboard_file_paths,
            authenticate_touch_id,
            keychain_load_secrets,
            keychain_save_secrets
        ])
        .run(tauri::generate_context!())
        .expect("error while running Vektor");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_restarts_when_target_is_missing() {
        assert_eq!(decide_resume_action(120, None), ResumeAction::StartOver);
    }

    #[test]
    fn upload_resumes_when_target_is_smaller() {
        assert_eq!(decide_resume_action(120, Some(48)), ResumeAction::ResumeFrom(48));
    }

    #[test]
    fn upload_skips_when_target_size_matches() {
        assert_eq!(decide_resume_action(120, Some(120)), ResumeAction::Skip);
    }

    #[test]
    fn upload_restarts_when_target_is_larger() {
        assert_eq!(decide_resume_action(120, Some(180)), ResumeAction::StartOver);
    }

    #[test]
    fn download_skips_when_final_file_is_already_complete() {
        assert_eq!(
            decide_download_action(256, Some(256), None),
            DownloadAction::SkipExisting
        );
    }

    #[test]
    fn download_finalizes_complete_part_file_without_network_copy() {
        assert_eq!(
            decide_download_action(256, None, Some(256)),
            DownloadAction::FinalizePart
        );
    }

    #[test]
    fn download_resumes_from_partial_part_file() {
        assert_eq!(
            decide_download_action(256, None, Some(64)),
            DownloadAction::ResumeFrom(64)
        );
    }

    #[test]
    fn download_restarts_when_partial_file_is_larger_than_remote() {
        assert_eq!(
            decide_download_action(256, None, Some(400)),
            DownloadAction::StartOver
        );
    }

    #[test]
    fn compact_secret_map_drops_empty_entries() {
        let mut map = HostSecretMap::new();
        map.insert("empty".to_string(), HostSecretEntry::default());
        map.insert(
            "kept".to_string(),
            HostSecretEntry {
                password: "secret".to_string(),
                ..HostSecretEntry::default()
            },
        );

        let compacted = compact_secret_map(map);
        assert_eq!(compacted.len(), 1);
        assert!(compacted.contains_key("kept"));
    }

    #[test]
    fn patch_json_mcp_config_replaces_legacy_entry_with_vektor() {
        let existing = r#"{
  "mcpServers": {
    "rea": { "command": "/usr/local/bin/rea", "args": ["mcp"] },
    "cyberv-shell": { "command": "node", "args": ["/tmp/cyberv-mcp.mjs"] }
  }
}"#;
        let updated = patch_json_mcp_config(
            Some(existing),
            "/Applications/Vektor.app/Contents/MacOS/Vektor",
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&updated).unwrap();
        assert!(parsed["mcpServers"].get("cyberv-shell").is_none());
        assert_eq!(parsed["mcpServers"]["rea"]["command"], "/usr/local/bin/rea");
        assert_eq!(
            parsed["mcpServers"]["vektor"]["command"],
            "/Applications/Vektor.app/Contents/MacOS/Vektor"
        );
        assert_eq!(parsed["mcpServers"]["vektor"]["args"], json!(["--mcp"]));
    }

    #[test]
    fn patch_codex_toml_mcp_config_replaces_legacy_and_preserves_other_sections() {
        let existing = "[mcp_servers.vmpal]\ncommand = \"/usr/bin/vmpal\"\n\n[mcp_servers.cyberv-shell]\ncommand = \"node\"\nargs = [\"/tmp/old.mjs\"]\n\n[features]\nmemories = true\n";
        let updated = patch_codex_toml_mcp_config(
            Some(existing),
            "/Applications/Vektor.app/Contents/MacOS/Vektor",
        );
        assert!(!updated.contains("[mcp_servers.cyberv-shell]"));
        assert!(updated.contains("[mcp_servers.vmpal]"));
        assert!(updated.contains("[features]"));
        assert!(updated.contains("[mcp_servers.vektor]"));
        assert!(updated.contains("args = [\"--mcp\"]"));
    }
}
