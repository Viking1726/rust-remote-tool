use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::net::Shutdown;
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine as _,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use ssh2::{ErrorCode, ExtendedData, FileStat, OpenFlags, OpenType, Session};
use tiny_http::{Header, Method, Response, Server};

const BRIDGE_ADDR: &str = "127.0.0.1:18555";

type Shells = Arc<Mutex<std::collections::HashMap<u64, ShellHandle>>>;

#[derive(Default)]
struct ShellRegistry {
    next_id: AtomicU64,
    shells: Shells,
}

struct ShellHandle {
    requests: mpsc::Sender<ShellRequest>,
    output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
}

enum ShellRequest {
    Input(String),
    ProbePwd(mpsc::Sender<Result<String, String>>),
}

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
fn connect_test(config: SshConfig) -> Result<ConnectionInfo, String> {
    connect_test_inner(config)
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
fn exec_remote(config: SshConfig, command: String) -> Result<ExecResult, String> {
    exec_remote_inner(config, command)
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
fn sftp_list(config: SshConfig, remote_path: String) -> Result<Vec<RemoteEntry>, String> {
    sftp_list_inner(config, remote_path)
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
fn sftp_upload_paths(
    config: SshConfig,
    local_paths: Vec<String>,
    remote_dir: String,
) -> Result<Vec<TransferResult>, String> {
    sftp_upload_paths_inner(config, local_paths, remote_dir)
}

fn sftp_upload_paths_inner(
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
                io::copy(&mut local_file, &mut remote_file).map_err(format_error)?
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
                io::copy(&mut local_file, &mut remote_file).map_err(format_error)?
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

fn sftp_upload_blobs_inner(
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
                io::copy(&mut cursor, &mut remote_file).map_err(format_error)?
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
                io::copy(&mut cursor, &mut remote_file).map_err(format_error)?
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
fn sftp_download_path(
    config: SshConfig,
    remote_path: String,
    local_dir: String,
) -> Result<TransferResult, String> {
    sftp_download_path_inner(config, remote_path, local_dir)
}

fn sftp_download_path_inner(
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
            let bytes = io::copy(&mut remote_file, &mut local_file).map_err(format_error)?;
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
            let bytes = io::copy(&mut remote_file, &mut local_file).map_err(format_error)?;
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

#[tauri::command]
fn shell_open(
    state: tauri::State<'_, ShellRegistry>,
    config: SshConfig,
    cols: u32,
    rows: u32,
) -> Result<ShellOpenResult, String> {
    shell_open_inner(&state, config, cols, rows)
}

fn shell_open_inner(
    state: &ShellRegistry,
    config: SshConfig,
    cols: u32,
    rows: u32,
) -> Result<ShellOpenResult, String> {
    let shell_id = state.next_id.fetch_add(1, Ordering::SeqCst) + 1;
    let (request_tx, request_rx) = mpsc::channel();
    let output = Arc::new(Mutex::new(String::new()));
    let stop = Arc::new(AtomicBool::new(false));

    let thread_output = Arc::clone(&output);
    let thread_stop = Arc::clone(&stop);
    thread::spawn(move || {
        run_shell_thread(config, cols, rows, request_rx, thread_output, thread_stop);
    });

    let handle = ShellHandle {
        requests: request_tx,
        output,
        stop,
    };
    state
        .shells
        .lock()
        .map_err(|_| "shell registry lock poisoned".to_string())?
        .insert(shell_id, handle);

    Ok(ShellOpenResult { shell_id })
}

#[tauri::command]
fn shell_write(
    state: tauri::State<'_, ShellRegistry>,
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
fn shell_pwd(state: tauri::State<'_, ShellRegistry>, shell_id: u64) -> Result<String, String> {
    shell_pwd_inner(&state, shell_id)
}

fn shell_pwd_inner(state: &ShellRegistry, shell_id: u64) -> Result<String, String> {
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
fn shell_poll(state: tauri::State<'_, ShellRegistry>, shell_id: u64) -> Result<String, String> {
    shell_poll_inner(&state, shell_id)
}

fn shell_poll_inner(state: &ShellRegistry, shell_id: u64) -> Result<String, String> {
    let shells = state
        .shells
        .lock()
        .map_err(|_| "shell registry lock poisoned".to_string())?;
    let shell = shells
        .get(&shell_id)
        .ok_or_else(|| format!("shell #{shell_id} not found"))?;
    let mut output = shell
        .output
        .lock()
        .map_err(|_| format!("shell #{shell_id} output lock poisoned"))?;
    let chunk = output.clone();
    output.clear();
    Ok(chunk)
}

#[tauri::command]
fn shell_close(state: tauri::State<'_, ShellRegistry>, shell_id: u64) -> Result<(), String> {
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

fn start_bridge_server() -> Result<()> {
    let registry = Arc::new(ShellRegistry::default());
    let server = bind_bridge_server(BRIDGE_ADDR)?;

    thread::spawn(move || {
        eprintln!("CyberV Shell bridge listening on http://{BRIDGE_ADDR}");
        for request in server.incoming_requests() {
            let registry = Arc::clone(&registry);
            thread::spawn(move || {
                handle_bridge_http_request(request, &registry);
            });
        }
    });

    Ok(())
}

fn bind_bridge_server(addr: &str) -> Result<Server> {
    Server::http(addr).map_err(|error| anyhow!("failed to bind {addr}: {error}"))
}

fn handle_bridge_http_request(mut request: tiny_http::Request, registry: &ShellRegistry) {
    if request.method() == &Method::Options {
        let response = empty_response(204);
        request.respond(response).ok();
        return;
    }

    let path = request.url().trim_start_matches('/').to_string();
    let mut body = String::new();
    if let Err(error) = request.as_reader().read_to_string(&mut body) {
        request
            .respond(json_response(
                json!({ "ok": false, "error": format!("read request body: {error}") }),
                400,
            ))
            .ok();
        return;
    }

    let payload: Value = match serde_json::from_str(&body) {
        Ok(payload) => payload,
        Err(error) => {
            request
                .respond(json_response(
                    json!({ "ok": false, "error": format!("parse request json: {error}") }),
                    400,
                ))
                .ok();
            return;
        }
    };

    let response = handle_bridge_request(registry, &path, payload)
        .map(|data| json!({ "ok": true, "data": data }))
        .unwrap_or_else(|error| json!({ "ok": false, "error": error }));
    request.respond(json_response(response, 200)).ok();
}

fn handle_bridge_request(
    registry: &ShellRegistry,
    path: &str,
    payload: Value,
) -> Result<Value, String> {
    match path {
        "connect_test" => to_value(connect_test_inner(read_config(&payload)?)?),
        "exec_remote" => to_value(exec_remote_inner(
            read_config(&payload)?,
            read_string(&payload, "command")?,
        )?),
        "sftp_list" => to_value(sftp_list_inner(
            read_config(&payload)?,
            read_string(&payload, "remotePath")?,
        )?),
        "sftp_upload_paths" => to_value(sftp_upload_paths_inner(
            read_config(&payload)?,
            read_string_vec(&payload, "localPaths")?,
            read_string(&payload, "remoteDir")?,
        )?),
        "sftp_upload_blobs" => to_value(sftp_upload_blobs_inner(
            read_config(&payload)?,
            read_upload_blobs(&payload, "files")?,
            read_string(&payload, "remoteDir")?,
        )?),
        "sftp_download_path" => to_value(sftp_download_path_inner(
            read_config(&payload)?,
            read_string(&payload, "remotePath")?,
            read_string(&payload, "localDir")?,
        )?),
        "shell_open" => to_value(shell_open_inner(
            registry,
            read_config(&payload)?,
            read_u32(&payload, "cols")?,
            read_u32(&payload, "rows")?,
        )?),
        "shell_write" => to_value(shell_write_inner(
            registry,
            read_u64(&payload, "shellId")?,
            read_string(&payload, "input")?,
        )?),
        "shell_poll" => to_value(shell_poll_inner(registry, read_u64(&payload, "shellId")?)?),
        "shell_pwd" => to_value(shell_pwd_inner(registry, read_u64(&payload, "shellId")?)?),
        "shell_close" => to_value(shell_close_inner(registry, read_u64(&payload, "shellId")?)?),
        _ => Err(format!("unknown bridge command: {path}")),
    }
}

fn read_config(payload: &Value) -> Result<SshConfig, String> {
    serde_json::from_value(
        payload
            .get("config")
            .cloned()
            .ok_or_else(|| "missing config".to_string())?,
    )
    .map_err(|error| format!("parse config: {error}"))
}

fn read_string(payload: &Value, key: &str) -> Result<String, String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| format!("missing string field: {key}"))
}

fn read_string_vec(payload: &Value, key: &str) -> Result<Vec<String>, String> {
    let values = payload
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing array field: {key}"))?;
    values
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(ToString::to_string)
                .ok_or_else(|| format!("array field {key} contains a non-string value"))
        })
        .collect()
}

fn read_upload_blobs(payload: &Value, key: &str) -> Result<Vec<UploadBlob>, String> {
    serde_json::from_value(
        payload
            .get(key)
            .cloned()
            .ok_or_else(|| format!("missing array field: {key}"))?,
    )
    .map_err(|error| format!("parse upload blobs: {error}"))
}

fn read_u32(payload: &Value, key: &str) -> Result<u32, String> {
    let value = payload
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing integer field: {key}"))?;
    u32::try_from(value).map_err(|_| format!("integer field {key} is too large"))
}

fn read_u64(payload: &Value, key: &str) -> Result<u64, String> {
    payload
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing integer field: {key}"))
}

fn to_value<T: Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| format!("serialize bridge response: {error}"))
}

fn json_response(value: Value, status_code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    let body = serde_json::to_vec(&value).unwrap_or_else(|error| {
        format!(r#"{{"ok":false,"error":"serialize response: {error}"}}"#).into_bytes()
    });
    let mut response = Response::from_data(body).with_status_code(status_code);
    add_bridge_headers(&mut response);
    response
}

fn empty_response(status_code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    let mut response = Response::from_data(Vec::new()).with_status_code(status_code);
    add_bridge_headers(&mut response);
    response
}

fn add_bridge_headers<R: Read>(response: &mut Response<R>) {
    for (name, value) in [
        ("Access-Control-Allow-Origin", "*"),
        ("Access-Control-Allow-Methods", "POST, OPTIONS"),
        ("Access-Control-Allow-Headers", "*"),
        ("Content-Type", "application/json"),
    ] {
        if let Ok(header) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(header);
        }
    }
}

fn run_shell_thread(
    config: SshConfig,
    cols: u32,
    rows: u32,
    request_rx: mpsc::Receiver<ShellRequest>,
    output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
) {
    if let Err(error) = run_shell_loop(config, cols, rows, request_rx, Arc::clone(&output), stop) {
        append_shell_output(&output, &format!("\r\nshell error: {error:#}\r\n"));
    }
}

fn run_shell_loop(
    config: SshConfig,
    cols: u32,
    rows: u32,
    request_rx: mpsc::Receiver<ShellRequest>,
    output: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    let session = connect(&config)?;
    let mut channel = session.channel_session().context("open shell channel")?;
    channel
        .request_pty("xterm-256color", None, Some((cols, rows, 0, 0)))
        .context("request remote PTY")?;
    channel.shell().context("start remote shell")?;
    session.set_blocking(false);

    let mut buffer = [0_u8; 8192];
    let mut pending_probe: Option<PwdProbe> = None;
    while !stop.load(Ordering::SeqCst) {
        match channel.read(&mut buffer) {
            Ok(0) => {
                if channel.eof() {
                    break;
                }
            }
            Ok(n) => {
                let chunk = String::from_utf8_lossy(&buffer[..n]).to_string();
                process_shell_output(&output, &mut pending_probe, &chunk);
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err).context("read shell output"),
        }

        while let Ok(request) = request_rx.try_recv() {
            match request {
                ShellRequest::Input(input) => {
                    write_channel_all(&mut channel, input.as_bytes()).context("write shell input")?;
                    flush_channel(&mut channel).context("flush shell input")?;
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
        thread::sleep(Duration::from_millis(12));
    }

    channel.close().ok();
    Ok(())
}

fn append_shell_output(output: &Arc<Mutex<String>>, chunk: &str) {
    if let Ok(mut output) = output.lock() {
        output.push_str(chunk);
    }
}

struct PwdProbe {
    reply: mpsc::Sender<Result<String, String>>,
    buffer: String,
}

fn shell_pwd_probe_command() -> String {
    "printf '\\036RF_PWD_BEGIN\\037'; pwd; printf '\\036RF_PWD_END\\037'\n".to_string()
}

fn process_shell_output(
    output: &Arc<Mutex<String>>,
    pending_probe: &mut Option<PwdProbe>,
    chunk: &str,
) {
    let Some(probe) = pending_probe.as_mut() else {
        append_shell_output(output, chunk);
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
        append_shell_output(output, &trailing);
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
    let jump_channel = jump_session
        .channel_direct_tcpip(&config.host, config.port, None)
        .with_context(|| format!("open direct tcpip {}:{} via jump host", config.host, config.port))?;
    jump_session.set_blocking(false);
    let (session_stream, bridge_stream) =
        UnixStream::pair().context("create local unix stream pair for jump bridge")?;

    spawn_jump_bridge(jump_channel, bridge_stream);

    let mut session = Session::new().context("create SSH session")?;
    session.set_tcp_stream(session_stream);
    session.handshake().context("SSH handshake through jump host")?;
    verify_host_key(&session, config.host_key_sha256.as_deref())?;
    authenticate(&session, config)?;

    if !session.authenticated() {
        bail!("SSH authentication failed");
    }

    Ok(session)
}

#[cfg(not(unix))]
fn connect_via_jump(_config: &SshConfig, _jump: &JumpConfig) -> Result<Session> {
    bail!("jump host support is only implemented for unix platforms")
}

#[cfg(unix)]
fn spawn_jump_bridge(channel: ssh2::Channel, stream: UnixStream) {
    thread::spawn(move || {
        run_jump_bridge_loop(channel, stream);
    });
}

#[cfg(unix)]
fn run_jump_bridge_loop(mut channel: ssh2::Channel, mut stream: UnixStream) {
    let _ = stream.set_nonblocking(true);
    let mut local_closed = false;
    let mut local_buffer = [0_u8; 8192];
    let mut remote_buffer = [0_u8; 8192];

    loop {
        let mut progressed = false;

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

        if !progressed {
            thread::sleep(Duration::from_millis(8));
        }
    }

    let _ = channel.close();
    let _ = stream.shutdown(Shutdown::Both);
}

#[cfg(unix)]
fn write_channel_all_nonblocking(channel: &mut ssh2::Channel, mut bytes: &[u8]) -> Result<()> {
    while !bytes.is_empty() {
        match std::io::Write::write(channel, bytes) {
            Ok(0) => {
                if channel.eof() {
                    bail!("jump channel closed while writing");
                }
                thread::sleep(Duration::from_millis(8));
            }
            Ok(n) => bytes = &bytes[n..],
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(8));
            }
            Err(error) => return Err(error).context("write to jump channel"),
        }
    }

    Ok(())
}

#[cfg(unix)]
fn write_stream_all_nonblocking(stream: &mut UnixStream, mut bytes: &[u8]) -> Result<()> {
    while !bytes.is_empty() {
        match std::io::Write::write(stream, bytes) {
            Ok(0) => bail!("local jump bridge socket closed while writing"),
            Ok(n) => bytes = &bytes[n..],
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(8));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupAction {
    Continue,
    Exit,
}

fn startup_action_for_bridge_result(result: Result<()>) -> StartupAction {
    if result.is_ok() {
        StartupAction::Continue
    } else {
        StartupAction::Exit
    }
}

fn main() {
    let bridge_result = start_bridge_server();
    if let Err(error) = &bridge_result {
        eprintln!("{error:#}");
    }
    if startup_action_for_bridge_result(bridge_result) == StartupAction::Exit {
        std::process::exit(0);
    }

    tauri::Builder::default()
        .manage(ShellRegistry::default())
        .invoke_handler(tauri::generate_handler![
            connect_test,
            exec_remote,
            sftp_list,
            sftp_upload_paths,
            sftp_download_path,
            shell_open,
            shell_write,
            shell_poll,
            shell_pwd,
            shell_close
        ])
        .run(tauri::generate_context!())
        .expect("error while running CyberV Shell");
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
    fn startup_exits_when_bridge_start_fails() {
        assert_eq!(
            startup_action_for_bridge_result(Err(anyhow!("failed to bind 127.0.0.1:18555"))),
            StartupAction::Exit
        );
    }

    #[test]
    fn startup_continues_when_bridge_start_succeeds() {
        assert_eq!(
            startup_action_for_bridge_result(Ok(())),
            StartupAction::Continue
        );
    }
}
