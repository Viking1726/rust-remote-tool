use std::fs::File;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine as _};
use clap::{Args, Parser, Subcommand};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use sha2::{Digest, Sha256};
use ssh2::{ExtendedData, FileStat, Session};

#[derive(Debug, Parser)]
#[command(name = "rust-remote-tool")]
#[command(about = "SSH remote shell and SFTP CLI", version)]
struct Cli {
    #[arg(long)]
    host: String,

    #[arg(long, default_value_t = 22)]
    port: u16,

    #[arg(long)]
    user: String,

    #[arg(long)]
    password: Option<String>,

    #[arg(long)]
    key: Option<PathBuf>,

    #[arg(long)]
    passphrase: Option<String>,

    /// Expected remote host key fingerprint, for example SHA256:abcd...
    #[arg(long)]
    host_key_sha256: Option<String>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Execute one command and print stdout/stderr.
    Exec(ExecArgs),

    /// Open an interactive remote shell.
    Shell,

    /// Run an SFTP operation.
    Sftp {
        #[command(subcommand)]
        command: SftpCommand,
    },
}

#[derive(Debug, Args)]
struct ExecArgs {
    command: String,
}

#[derive(Debug, Subcommand)]
enum SftpCommand {
    /// List a remote directory.
    Ls { remote: PathBuf },

    /// Download a remote file to a local file.
    Get {
        remote: PathBuf,
        local: Option<PathBuf>,
    },

    /// Upload a local file to a remote path.
    Put { local: PathBuf, remote: PathBuf },

    /// Create a remote directory.
    Mkdir { remote: PathBuf },

    /// Remove a remote file.
    Rm { remote: PathBuf },

    /// Remove a remote directory.
    Rmdir { remote: PathBuf },

    /// Rename or move a remote path.
    Rename { from: PathBuf, to: PathBuf },

    /// Change remote file permissions. Example: chmod /tmp/a.sh 755
    Chmod { remote: PathBuf, mode: String },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let session = connect(&cli)?;

    match cli.command {
        Command::Exec(args) => exec_command(&session, &args.command),
        Command::Shell => interactive_shell(&session),
        Command::Sftp { command } => sftp_command(&session, command),
    }
}

fn connect(cli: &Cli) -> Result<Session> {
    let addr = format!("{}:{}", cli.host, cli.port);
    let tcp = TcpStream::connect(&addr).with_context(|| format!("connect to {addr}"))?;
    tcp.set_read_timeout(Some(Duration::from_secs(30)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;

    let mut session = Session::new().context("create SSH session")?;
    session.set_tcp_stream(tcp);
    session.handshake().context("SSH handshake")?;
    verify_host_key(&session, cli.host_key_sha256.as_deref())?;

    authenticate(&session, cli)?;

    if !session.authenticated() {
        bail!("SSH authentication failed");
    }

    Ok(session)
}

fn verify_host_key(session: &Session, expected: Option<&str>) -> Result<()> {
    let actual = host_key_sha256(session)?;

    match expected {
        Some(expected) if normalize_fingerprint(expected) == normalize_fingerprint(&actual) => {
            Ok(())
        }
        Some(expected) => {
            bail!("host key mismatch: expected {expected}, got {actual}");
        }
        None => {
            eprintln!("warning: host key not verified; pin it with --host-key-sha256 {actual}");
            Ok(())
        }
    }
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

fn authenticate(session: &Session, cli: &Cli) -> Result<()> {
    if let Some(key) = &cli.key {
        session
            .userauth_pubkey_file(&cli.user, None, key, cli.passphrase.as_deref())
            .with_context(|| format!("authenticate {} with key {}", cli.user, key.display()))?;
        return Ok(());
    }

    if let Some(password) = &cli.password {
        session
            .userauth_password(&cli.user, password)
            .with_context(|| format!("authenticate {} with password", cli.user))?;
        return Ok(());
    }

    if session.userauth_agent(&cli.user).is_ok() {
        return Ok(());
    }

    for key in default_private_keys() {
        if !key.exists() {
            continue;
        }

        if session
            .userauth_pubkey_file(&cli.user, None, &key, cli.passphrase.as_deref())
            .is_ok()
        {
            return Ok(());
        }
    }

    let password = rpassword::prompt_password(format!("{}@{} password: ", cli.user, cli.host))
        .context("read password")?;
    session
        .userauth_password(&cli.user, &password)
        .with_context(|| format!("authenticate {} with prompted password", cli.user))?;

    Ok(())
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

fn exec_command(session: &Session, command: &str) -> Result<()> {
    let mut channel = session.channel_session().context("open exec channel")?;
    channel
        .handle_extended_data(ExtendedData::Merge)
        .context("merge remote stderr into stdout")?;
    channel
        .exec(command)
        .with_context(|| format!("execute remote command: {command}"))?;

    io::copy(&mut channel, &mut io::stdout()).context("stream remote output to stdout")?;

    channel
        .wait_close()
        .context("wait for exec channel close")?;
    let status = channel.exit_status().context("read remote exit status")?;
    if status != 0 {
        bail!("remote command exited with status {status}");
    }

    Ok(())
}

fn interactive_shell(session: &Session) -> Result<()> {
    let (cols, rows) = terminal::size().unwrap_or((120, 30));
    let mut channel = session.channel_session().context("open shell channel")?;
    channel
        .request_pty(
            "xterm-256color",
            None,
            Some((cols as u32, rows as u32, 0, 0)),
        )
        .context("request remote PTY")?;
    channel.shell().context("start remote shell")?;

    session.set_blocking(false);
    terminal::enable_raw_mode().context("enable local terminal raw mode")?;
    let shell_result = run_shell_event_loop(&mut channel);
    terminal::disable_raw_mode().context("disable local terminal raw mode")?;

    session.set_blocking(true);
    shell_result?;
    channel
        .wait_close()
        .context("wait for shell channel close")?;

    Ok(())
}

fn run_shell_event_loop(channel: &mut ssh2::Channel) -> Result<()> {
    let mut stdout = io::stdout();
    let mut buffer = [0_u8; 8192];

    loop {
        match channel.read(&mut buffer) {
            Ok(0) => {
                if channel.eof() {
                    break;
                }
            }
            Ok(n) => {
                stdout.write_all(&buffer[..n])?;
                stdout.flush()?;
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
            Err(err) => return Err(err).context("read remote shell output"),
        }

        if event::poll(Duration::from_millis(10)).context("poll local terminal events")? {
            match event::read().context("read local terminal event")? {
                Event::Key(key) => {
                    if key.kind == KeyEventKind::Release {
                        continue;
                    }

                    if key.code == KeyCode::Char(']')
                        && key.modifiers.contains(KeyModifiers::CONTROL)
                    {
                        channel.close().ok();
                        break;
                    }

                    let bytes = key_event_to_bytes(key)?;
                    if !bytes.is_empty() {
                        write_channel_all(channel, &bytes).context("write remote shell input")?;
                        flush_channel(channel).context("flush remote shell input")?;
                    }
                }
                Event::Paste(text) => {
                    write_channel_all(channel, text.as_bytes()).context("paste to remote shell")?;
                    flush_channel(channel).context("flush pasted input")?;
                }
                Event::Resize(cols, rows) => {
                    channel
                        .request_pty_size(cols as u32, rows as u32, None, None)
                        .context("resize remote PTY")?;
                }
                _ => {}
            }
        }

        if channel.eof() {
            break;
        }
    }

    Ok(())
}

fn write_channel_all(channel: &mut ssh2::Channel, mut bytes: &[u8]) -> Result<()> {
    while !bytes.is_empty() {
        match channel.write(bytes) {
            Ok(0) => {
                if channel.eof() {
                    bail!("remote shell channel closed while writing");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(n) => bytes = &bytes[n..],
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err).context("write remote shell channel"),
        }
    }

    Ok(())
}

fn flush_channel(channel: &mut ssh2::Channel) -> Result<()> {
    loop {
        match channel.flush() {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(err) => return Err(err).context("flush remote shell channel"),
        }
    }
}

fn key_event_to_bytes(key: KeyEvent) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();

    match key.code {
        KeyCode::Backspace => bytes.push(0x7f),
        KeyCode::Enter => bytes.push(b'\r'),
        KeyCode::Left => bytes.extend_from_slice(b"\x1b[D"),
        KeyCode::Right => bytes.extend_from_slice(b"\x1b[C"),
        KeyCode::Up => bytes.extend_from_slice(b"\x1b[A"),
        KeyCode::Down => bytes.extend_from_slice(b"\x1b[B"),
        KeyCode::Home => bytes.extend_from_slice(b"\x1b[H"),
        KeyCode::End => bytes.extend_from_slice(b"\x1b[F"),
        KeyCode::PageUp => bytes.extend_from_slice(b"\x1b[5~"),
        KeyCode::PageDown => bytes.extend_from_slice(b"\x1b[6~"),
        KeyCode::Tab | KeyCode::BackTab => bytes.push(b'\t'),
        KeyCode::Delete => bytes.extend_from_slice(b"\x1b[3~"),
        KeyCode::Esc => bytes.push(0x1b),
        KeyCode::Char(character) => {
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                let control = ctrl_char(character)
                    .ok_or_else(|| anyhow!("unsupported control character: {character:?}"))?;
                bytes.push(control);
            } else {
                let mut utf8 = [0_u8; 4];
                bytes.extend_from_slice(character.encode_utf8(&mut utf8).as_bytes());
            }
        }
        _ => {}
    }

    Ok(bytes)
}

fn ctrl_char(character: char) -> Option<u8> {
    let upper = character.to_ascii_uppercase();
    if upper.is_ascii_alphabetic() {
        return Some((upper as u8) - b'@');
    }

    match character {
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}

fn sftp_command(session: &Session, command: SftpCommand) -> Result<()> {
    let sftp = session.sftp().context("open SFTP subsystem")?;

    match command {
        SftpCommand::Ls { remote } => {
            let entries = sftp
                .readdir(&remote)
                .with_context(|| format!("list remote directory {}", remote.display()))?;

            for (path, stat) in entries {
                println!("{}\t{}", format_file_stat(&stat), path.display());
            }
        }
        SftpCommand::Get { remote, local } => {
            let local = local.unwrap_or_else(|| {
                remote
                    .file_name()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."))
            });
            let mut remote_file = sftp
                .open(&remote)
                .with_context(|| format!("open remote file {}", remote.display()))?;
            let mut local_file = File::create(&local)
                .with_context(|| format!("create local file {}", local.display()))?;
            io::copy(&mut remote_file, &mut local_file)
                .with_context(|| format!("download {} to {}", remote.display(), local.display()))?;
            println!("downloaded {} -> {}", remote.display(), local.display());
        }
        SftpCommand::Put { local, remote } => {
            let mut local_file = File::open(&local)
                .with_context(|| format!("open local file {}", local.display()))?;
            let mut remote_file = sftp
                .create(&remote)
                .with_context(|| format!("create remote file {}", remote.display()))?;
            io::copy(&mut local_file, &mut remote_file)
                .with_context(|| format!("upload {} to {}", local.display(), remote.display()))?;
            println!("uploaded {} -> {}", local.display(), remote.display());
        }
        SftpCommand::Mkdir { remote } => {
            sftp.mkdir(&remote, 0o755)
                .with_context(|| format!("create remote directory {}", remote.display()))?;
            println!("created {}", remote.display());
        }
        SftpCommand::Rm { remote } => {
            sftp.unlink(&remote)
                .with_context(|| format!("remove remote file {}", remote.display()))?;
            println!("removed {}", remote.display());
        }
        SftpCommand::Rmdir { remote } => {
            sftp.rmdir(&remote)
                .with_context(|| format!("remove remote directory {}", remote.display()))?;
            println!("removed directory {}", remote.display());
        }
        SftpCommand::Rename { from, to } => {
            sftp.rename(&from, &to, None)
                .with_context(|| format!("rename {} to {}", from.display(), to.display()))?;
            println!("renamed {} -> {}", from.display(), to.display());
        }
        SftpCommand::Chmod { remote, mode } => {
            let mode = parse_octal_mode(&mode)?;
            let stat = FileStat {
                size: None,
                uid: None,
                gid: None,
                perm: Some(mode),
                atime: None,
                mtime: None,
            };
            sftp.setstat(&remote, stat)
                .with_context(|| format!("chmod {:o} {}", mode, remote.display()))?;
            println!("chmod {:o} {}", mode, remote.display());
        }
    }

    Ok(())
}

fn parse_octal_mode(mode: &str) -> Result<u32> {
    let mode = mode.trim();
    let trimmed = if let Some(rest) = mode.strip_prefix("0o") {
        rest
    } else if mode != "0" {
        mode.trim_start_matches('0')
    } else {
        mode
    };
    if trimmed.is_empty() {
        bail!("mode cannot be empty");
    }

    u32::from_str_radix(trimmed, 8).with_context(|| format!("parse octal mode: {mode}"))
}

fn format_file_stat(stat: &FileStat) -> String {
    let size = stat
        .size
        .map(|value| value.to_string())
        .unwrap_or_else(|| "-".to_string());
    let perm = stat
        .perm
        .map(|value| format!("{value:o}"))
        .unwrap_or_else(|| "---------".to_string());

    format!("{perm:>10} {size:>12}")
}
