import { formatConnectFailure, shouldEchoLocalInterrupt } from "./session-state.js";
import { buildPaletteItems, resolvePaletteAction } from "./palette-search.js";
import { parseJumpInput, parseJumpSpec, parseSshShortcut } from "./ssh-command.js";
import {
  activateSession,
  appendSessionOutput,
  createSessionRecord,
  findReusableSession,
  updateSession,
} from "./session-registry.js";

const bridgeOrigin = "http://127.0.0.1:18555";
const terminalShell = document.querySelector(".terminal-shell");
const terminalFrame = document.querySelector(".terminal-frame");
const transferHud = document.querySelector("#transfer-hud");
const transferTitle = document.querySelector("#transfer-title");
const transferDetail = document.querySelector("#transfer-detail");
const transferBar = document.querySelector("#transfer-bar");
const transferFill = document.querySelector("#transfer-fill");
const connectionBadge = document.querySelector("#connection-badge");
const hostsToggle = document.querySelector("#hosts-toggle");
const hostsOverlay = document.querySelector("#hosts-overlay");
const hostsBackdrop = document.querySelector("#hosts-backdrop");
const hostsClose = document.querySelector("#hosts-close");
const hostsNew = document.querySelector("#hosts-new");
const hostsForm = document.querySelector("#hosts-form");
const hostIdInput = document.querySelector("#host-id");
const hostNameInput = document.querySelector("#host-name");
const hostCommandInput = document.querySelector("#host-command");
const hostPasswordInput = document.querySelector("#host-password");
const hostPassphraseInput = document.querySelector("#host-passphrase");
const hostJumpCommandInput = document.querySelector("#host-jump-command");
const hostJumpPasswordInput = document.querySelector("#host-jump-password");
const hostJumpPassphraseInput = document.querySelector("#host-jump-passphrase");
const hostsReset = document.querySelector("#hosts-reset");
const saveCurrentHost = document.querySelector("#save-current-host");
const hostsList = document.querySelector("#hosts-list");
const hostsEmpty = document.querySelector("#hosts-empty");
const hostsCount = document.querySelector("#hosts-count");
const hostsToggleCount = document.querySelector("#hosts-toggle-count");
const paletteOverlay = document.querySelector("#palette-overlay");
const paletteBackdrop = document.querySelector("#palette-backdrop");
const paletteInput = document.querySelector("#palette-input");
const paletteList = document.querySelector("#palette-list");
const hostsStorageKey = "remote-forge.saved-hosts.v1";
const appTitle = "CyberV Shell";

if (navigator.userAgent.includes("Mac")) {
  document.body.classList.add("is-macos-overlay");
}

const fitAddon = new FitAddon.FitAddon();
const term = new Terminal({
  allowProposedApi: false,
  cursorBlink: true,
  convertEol: false,
  fontFamily: "SFMono-Regular, Menlo, Consolas, monospace",
  fontSize: 14,
  lineHeight: 1.18,
  scrollback: 8000,
  theme: {
    background: "#050805",
    foreground: "#e8f5c8",
    cursor: "#b7f05a",
    selectionBackground: "#31512b",
    black: "#050805",
    red: "#e65c4f",
    green: "#b7f05a",
    yellow: "#f1b65d",
    blue: "#7fc7ff",
    magenta: "#d7a2ff",
    cyan: "#78e4c5",
    white: "#f2efd8",
    brightBlack: "#5b6557",
    brightRed: "#ff7a67",
    brightGreen: "#d3ff78",
    brightYellow: "#ffd47c",
    brightBlue: "#9bd7ff",
    brightMagenta: "#e4bdff",
    brightCyan: "#94f4da",
    brightWhite: "#fffbe0",
  },
});

term.loadAddon(fitAddon);
term.open(document.querySelector("#terminal"));
fitTerminal();
term.focus();

let mode = "local";
let localLine = "";
let shellId = null;
let currentConfig = null;
let currentConnectCommand = null;
let dragDepth = 0;
let savedHosts = loadSavedHosts();
let transferHudTimer = null;
let sessions = [];
let activeSessionId = null;
let currentStateLabel = "Ready";
let paletteItems = [];
let paletteActiveIndex = 0;
const pollingShellIds = new Set();

setConnectionBadge("Ready");
writeLocalPrompt();
installTransferHooks();
installShortcutDownloads();
installHostsUi();
installPaletteUi();
renderHosts();

window.addEventListener("resize", fitTerminal);
document.addEventListener("keydown", handleGlobalKeydown);
term.onData((data) => {
  if (mode === "shell") {
    sendShellInput(data);
    return;
  }
  handleLocalInput(data);
});

function fitTerminal() {
  fitAddon.fit();
}

function getActiveSession() {
  return sessions.find((session) => session.id === activeSessionId) || null;
}

function syncActiveSessionGlobals() {
  const session = getActiveSession();
  shellId = session?.shellId ?? null;
  currentConfig = session?.config ?? null;
  currentConnectCommand = session?.connectCommand ?? null;
  mode = session?.connected ? "shell" : "local";
  setConnectionBadge(session ? currentSessionBadgeLabel(session) : "Ready");
}

function currentSessionBadgeLabel(session) {
  if (session.connected) {
    return "Connected";
  }
  if (session.failed) {
    return "Failed";
  }
  if (session.connecting) {
    return "Connecting";
  }
  return "Ready";
}

function renderActiveSession() {
  const session = getActiveSession();
  term.clear();
  if (session?.output) {
    term.write(session.output);
  }
  syncActiveSessionGlobals();
  term.focus();
}

function replaceSessions(nextSessions) {
  sessions = nextSessions;
  syncActiveSessionGlobals();
}

function patchSession(sessionId, patch) {
  replaceSessions(updateSession(sessions, sessionId, patch));
}

function setActiveSession(sessionId) {
  activeSessionId = sessionId;
  replaceSessions(activateSession(sessions, sessionId));
  renderActiveSession();
}

function appendToSessionOutput(sessionId, chunk) {
  replaceSessions(appendSessionOutput(sessions, sessionId, chunk));
  if (activeSessionId === sessionId) {
    term.write(chunk);
  }
}

function setStatus(label) {
  document.title = label === "Ready" ? appTitle : `${appTitle} - ${label}`;
}

function setConnectionBadge(label) {
  currentStateLabel = label;
  setStatus(label);
  connectionBadge.textContent = label;
  connectionBadge.className = `connection-badge ${label.toLowerCase()}`;
}

function showTransferHud(title, detail, progress = null) {
  if (transferHudTimer !== null) {
    window.clearTimeout(transferHudTimer);
    transferHudTimer = null;
  }

  transferTitle.textContent = title;
  transferDetail.textContent = detail;
  transferHud.classList.remove("hidden");

  if (typeof progress === "number") {
    transferBar.classList.remove("indeterminate");
    transferFill.style.width = `${Math.max(0, Math.min(100, progress))}%`;
    return;
  }

  transferBar.classList.add("indeterminate");
  transferFill.style.width = "";
}

function finishTransferHud(title, detail, isError = false) {
  transferTitle.textContent = title;
  transferDetail.textContent = detail;
  transferBar.classList.remove("indeterminate");
  transferFill.style.width = "100%";
  if (isError) {
    transferFill.style.width = "100%";
  }
  transferHud.classList.remove("hidden");
  transferHudTimer = window.setTimeout(() => {
    transferHud.classList.add("hidden");
    transferFill.style.width = "";
    transferBar.classList.add("indeterminate");
    transferHudTimer = null;
  }, isError ? 2800 : 1800);
}

async function call(command, args) {
  const response = await fetch(`${bridgeOrigin}/${command}`, {
    method: "POST",
    headers: {
      "Content-Type": "text/plain;charset=UTF-8",
    },
    body: JSON.stringify(args ?? {}),
  });

  if (!response.ok) {
    throw new Error(`bridge http ${response.status}`);
  }

  const payload = await response.json();
  if (!payload.ok) {
    throw new Error(payload.error || "bridge command failed");
  }

  return payload.data;
}

function handleLocalInput(data) {
  for (const char of data) {
    if (char === "\r") {
      term.write("\r\n");
      const command = localLine.trim();
      localLine = "";
      runLocalCommand(command);
      continue;
    }

    if (char === "\u007f") {
      if (localLine.length > 0) {
        localLine = localLine.slice(0, -1);
        term.write("\b \b");
      }
      continue;
    }

    if (char === "\u0003") {
      if (shouldEchoLocalInterrupt(localLine)) {
        term.write("^C\r\n");
      }
      localLine = "";
      writeLocalPrompt();
      continue;
    }

    if (char >= " " && char !== "\u007f") {
      localLine += char;
      term.write(char);
    }
  }
}

async function runLocalCommand(command) {
  if (!command) {
    writeLocalPrompt();
    return;
  }

  if (command === "clear") {
    term.clear();
    writeLocalPrompt();
    return;
  }

  if (command === "hosts") {
    openHostsOverlay();
    writeLocalPrompt();
    return;
  }

  if (command.startsWith("connect ")) {
    const hostName = command.slice("connect ".length).trim();
    const host = savedHosts.find((item) => item.name === hostName);
    if (!host) {
      term.writeln(`unknown saved host: ${hostName}`);
      writeLocalPrompt();
      return;
    }

    await connectSavedHost(host);
    return;
  }

  await connectWithCommand(command);
}

async function connectWithCommand(command, overrides = {}) {
  const target = parseSshShortcut(command);
  if (!target) {
    term.writeln(`unknown command: ${command}`);
    term.writeln("type: ssh user@host");
    term.writeln("or: ssh -p 2222 -i ~/.ssh/id_ed25519 user@host");
    term.writeln("or: ssh -J jump@bastion user@host");
    term.writeln("or: hosts");
    writeLocalPrompt();
    return;
  }

  const config = {
    host: target.host,
    port: target.port,
    user: target.user,
    password: overrides.password ?? null,
    key: target.key ?? null,
    passphrase: overrides.passphrase ?? null,
    hostKeySha256: null,
    jump: mergeJumpConfig(target.jump, overrides.jump),
  };
  const hostId = overrides.hostId ?? null;
  const targetLabel = overrides.label || null;
  const reusable = findReusableSession(sessions, { hostId, command });
  if (reusable) {
    setActiveSession(reusable.id);
    return;
  }

  const sessionId = crypto.randomUUID();
  const sessionTitle = targetLabel || `${target.user}@${target.host}`;
  const sessionRecord = {
    ...createSessionRecord({
      id: sessionId,
      hostId,
      title: sessionTitle,
      command,
    }),
    config,
    connectCommand: command,
    connecting: true,
    failed: false,
  };
  activeSessionId = sessionId;
  replaceSessions(activateSession([...sessions, sessionRecord], sessionId));
  renderActiveSession();

  try {
    appendToSessionOutput(sessionId, `connecting to ${target.user}@${target.host}:${target.port}...\r\n`);
    const info = await call("connect_test", { config });
    document.title = `${appTitle} - ${info.user}@${info.host}`;
    appendToSessionOutput(sessionId, `connected. host key ${info.hostKeySha256}\r\n`);
    const initialDir = await resolveRemoteDir(config);
    if (initialDir) {
      appendToSessionOutput(sessionId, `upload target: ${initialDir}\r\n`);
    }
    patchSession(sessionId, { connecting: false, failed: false });
    await openShell(sessionId, config);
  } catch (error) {
    patchSession(sessionId, {
      connecting: false,
      failed: true,
      connected: false,
      shellId: null,
    });
    appendToSessionOutput(
      sessionId,
      formatConnectFailure({
        errorMessage: error.message,
        label: targetLabel,
        user: target.user,
        host: target.host,
        port: target.port,
      }) + "\r\n",
    );
    syncActiveSessionGlobals();
    writeLocalPrompt();
  }
}

function writeLocalPrompt() {
  mode = "local";
  term.focus();
}

function mergeJumpConfig(parsedJump, overrideJump) {
  if (!parsedJump && !overrideJump) {
    return null;
  }

  const source = overrideJump || parsedJump;
  return {
    host: source.host,
    port: source.port,
    user: source.user,
    password: source.password ?? null,
    key: source.key ?? null,
    passphrase: source.passphrase ?? null,
    hostKeySha256: null,
  };
}

async function openShell(sessionId, config) {
  if (!config) {
    throw new Error("missing SSH config");
  }

  const result = await call("shell_open", {
    config,
    cols: term.cols,
    rows: term.rows,
  });
  patchSession(sessionId, {
    shellId: result.shellId,
    connected: true,
    connecting: false,
    failed: false,
  });
  syncActiveSessionGlobals();
}

async function sendShellInput(input) {
  const session = getActiveSession();
  if (session?.shellId == null) {
    return;
  }

  try {
    await call("shell_write", { shellId: session.shellId, input });
  } catch (error) {
    appendToSessionOutput(session.id, `\r\nerror: ${error.message}\r\n`);
    patchSession(session.id, { connected: false, connecting: false, failed: true, shellId: null });
    syncActiveSessionGlobals();
  }
}

setInterval(pollAllShellOutput, 80);

function pollAllShellOutput() {
  for (const session of sessions) {
    if (session.shellId == null || pollingShellIds.has(session.id)) {
      continue;
    }
    pollShellOutput(session.id, session.shellId);
  }
}

async function pollShellOutput(sessionId, currentShellId) {
  pollingShellIds.add(sessionId);
  try {
    const chunk = await call("shell_poll", { shellId: currentShellId });
    if (chunk) {
      appendToSessionOutput(sessionId, chunk);
    }
  } catch (error) {
    appendToSessionOutput(sessionId, `\r\nshell closed: ${error.message}\r\n`);
    patchSession(sessionId, {
      shellId: null,
      connected: false,
      connecting: false,
      failed: true,
    });
    syncActiveSessionGlobals();
  } finally {
    pollingShellIds.delete(sessionId);
  }
}

async function disconnectCurrentSession() {
  const session = getActiveSession();
  if (!session?.shellId) {
    return;
  }

  try {
    await call("shell_close", { shellId: session.shellId });
  } catch (error) {
    appendToSessionOutput(session.id, `\r\nwarning: ${error.message}\r\n`);
  }

  patchSession(session.id, {
    shellId: null,
    connected: false,
    connecting: false,
  });
  syncActiveSessionGlobals();
}

async function resolveRemoteDir(config = currentConfig) {
  if (!config) {
    return null;
  }

  const result = await call("exec_remote", {
    config,
    command: "pwd",
  });
  const dir = result.output.trim();
  return dir || null;
}

function installTransferHooks() {
  document.addEventListener("dragenter", handleDragEnter);
  document.addEventListener("dragover", handleDragOver);
  document.addEventListener("dragleave", handleDragLeave);
  document.addEventListener("drop", handleDrop);
  document.addEventListener("paste", handlePaste);
  installTauriDragDrop();
}

function installShortcutDownloads() {
  terminalFrame.addEventListener("mousedown", handleTerminalShortcutDownload, true);
}

async function handleTerminalShortcutDownload(event) {
  if ((!event.metaKey && !event.altKey) || mode !== "shell" || !currentConfig) {
    return;
  }

  const target = event.target;
  if (!(target instanceof HTMLElement) || !target.closest("#terminal")) {
    return;
  }

  const token = getTerminalTokenFromPointer(event);
  if (!token) {
    return;
  }

  event.preventDefault();
  event.stopPropagation();
  await downloadRemoteToken(token);
}

function getTerminalTokenFromPointer(event) {
  const screen = terminalFrame.querySelector(".xterm-screen");
  if (!(screen instanceof HTMLElement)) {
    return null;
  }

  const rect = screen.getBoundingClientRect();
  const cell = term?._core?._renderService?.dimensions?.css?.cell;
  const cellWidth = cell?.width || rect.width / Math.max(term.cols, 1);
  const cellHeight = cell?.height || rect.height / Math.max(term.rows, 1);
  if (!cellWidth || !cellHeight) {
    return null;
  }

  const x = event.clientX - rect.left;
  const y = event.clientY - rect.top;
  if (x < 0 || y < 0 || x > rect.width || y > rect.height) {
    return null;
  }

  const col = Math.floor(x / cellWidth);
  const row = Math.floor(y / cellHeight);
  const line = term.buffer.active.getLine(term.buffer.active.viewportY + row);
  if (!line) {
    return null;
  }

  const text = line.translateToString(true);
  if (!text.trim()) {
    return null;
  }

  return extractTokenAtColumn(text, col);
}

function extractTokenAtColumn(text, col) {
  if (!text) {
    return null;
  }

  const chars = Array.from(text);
  const safeCol = Math.max(0, Math.min(chars.length - 1, col));
  const isBoundary = (char) => /\s/.test(char) || ["|", ":", ";", "(", ")", "[", "]", "{", "}", ","].includes(char);

  let cursor = safeCol;
  if (isBoundary(chars[cursor] || "")) {
    if (cursor > 0 && !isBoundary(chars[cursor - 1])) {
      cursor -= 1;
    } else if (cursor + 1 < chars.length && !isBoundary(chars[cursor + 1])) {
      cursor += 1;
    } else {
      return null;
    }
  }

  let start = cursor;
  let end = cursor;
  while (start > 0 && !isBoundary(chars[start - 1])) {
    start -= 1;
  }
  while (end + 1 < chars.length && !isBoundary(chars[end + 1])) {
    end += 1;
  }

  const token = chars.slice(start, end + 1).join("").replace(/^['"`]+|['"`]+$/g, "");
  return token || null;
}

async function downloadRemoteToken(token) {
  try {
    const remotePath = await resolveClickedRemotePath(token);
    showTransferHud("Downloading", `${remotePath} -> ~/Downloads`);
    const result = await call("sftp_download_path", {
      config: currentConfig,
      remotePath,
      localDir: "~/Downloads",
    });
    finishTransferHud(downloadTransferHudTitle(result), result.localPath);
    term.writeln(`\r\n${formatTransferMessage("download", result)}`);
  } catch (error) {
    finishTransferHud("Download Failed", error.message, true);
    term.writeln(`\r\ndownload failed: ${error.message}`);
  }
}

async function resolveClickedRemotePath(token) {
  const cleaned = token.trim();
  if (!cleaned) {
    throw new Error("no file name under cursor");
  }

  if (cleaned.startsWith("/")) {
    return cleaned;
  }

  if (cleaned.startsWith("~/")) {
    const home = await resolveRemoteHome();
    return `${home}/${cleaned.slice(2)}`;
  }

  const cwd = await resolveShellUploadTarget();
  return `${cwd.replace(/\/+$/, "")}/${cleaned}`;
}

async function resolveRemoteHome() {
  if (!currentConfig) {
    throw new Error("remote session is not connected");
  }

  const result = await call("exec_remote", {
    config: currentConfig,
    command: "printf %s \"$HOME\"",
  });
  const home = result.output.trim();
  if (!home) {
    throw new Error("cannot resolve remote home");
  }
  return home;
}

function handleDragEnter(event) {
  if (!hasFiles(event.dataTransfer)) {
    return;
  }
  event.preventDefault();
  dragDepth += 1;
  terminalShell.classList.add("drag-active");
}

function handleDragOver(event) {
  if (!hasFiles(event.dataTransfer)) {
    return;
  }
  event.preventDefault();
  event.dataTransfer.dropEffect = "copy";
}

function handleDragLeave(event) {
  if (!hasFiles(event.dataTransfer)) {
    return;
  }
  event.preventDefault();
  dragDepth = Math.max(0, dragDepth - 1);
  if (dragDepth === 0) {
    terminalShell.classList.remove("drag-active");
  }
}

async function handleDrop(event) {
  if (!hasFiles(event.dataTransfer)) {
    return;
  }
  event.preventDefault();
  dragDepth = 0;
  terminalShell.classList.remove("drag-active");
  await uploadBrowserFiles(Array.from(event.dataTransfer.files || []));
}

async function installTauriDragDrop() {
  const tauri = window.__TAURI__;
  if (!tauri) {
    return;
  }

  try {
    if (tauri.webview?.getCurrentWebview) {
      const webview = tauri.webview.getCurrentWebview();
      await webview.onDragDropEvent(handleTauriDragDropEvent);
      return;
    }

    if (tauri.window?.getCurrentWindow) {
      const currentWindow = tauri.window.getCurrentWindow();
      await currentWindow.onDragDropEvent(handleTauriDragDropEvent);
      return;
    }

    if (tauri.event?.listen) {
      await tauri.event.listen("tauri://drag-enter", () => setDragActive(true));
      await tauri.event.listen("tauri://drag-leave", () => setDragActive(false));
      await tauri.event.listen("tauri://drag-drop", (event) => {
        setDragActive(false);
        uploadLocalPaths(pathsFromDropPayload(event.payload));
      });
    }
  } catch (error) {
    term.writeln(`\r\nfile drop setup failed: ${error.message}`);
  }
}

function handleTauriDragDropEvent(event) {
  const payload = event.payload || event;
  if (payload.type === "over" || payload.type === "enter") {
    setDragActive(true);
    return;
  }

  if (payload.type === "drop") {
    setDragActive(false);
    uploadLocalPaths(pathsFromDropPayload(payload));
    return;
  }

  setDragActive(false);
}

function pathsFromDropPayload(payload) {
  if (Array.isArray(payload)) {
    return payload;
  }
  if (Array.isArray(payload?.paths)) {
    return payload.paths;
  }
  if (typeof payload?.path === "string") {
    return [payload.path];
  }
  return [];
}

async function handlePaste(event) {
  if (!hasFiles(event.clipboardData)) {
    return;
  }
  event.preventDefault();
  await uploadBrowserFiles(Array.from(event.clipboardData.files || []));
}

function hasFiles(dataTransfer) {
  if (!dataTransfer) {
    return false;
  }
  const types = Array.from(dataTransfer.types || []);
  return types.includes("Files") || (dataTransfer.files && dataTransfer.files.length > 0);
}

function setDragActive(active) {
  if (active) {
    terminalShell.classList.add("drag-active");
  } else {
    terminalShell.classList.remove("drag-active");
    dragDepth = 0;
  }
}

async function uploadLocalPaths(paths) {
  if (!paths.length) {
    term.writeln("\r\nupload skipped: no local file path received");
    return;
  }

  if (!currentConfig || mode !== "shell") {
    term.writeln("\r\nupload skipped: connect with ssh first");
    return;
  }

  try {
    const destination = await resolveShellUploadTarget();
    showTransferHud("Uploading", `${paths.length} file(s) -> ${destination}`);
    term.writeln(`\r\nuploading ${paths.length} file(s) to ${destination}...`);
    const results = await call("sftp_upload_paths", {
      config: currentConfig,
      localPaths: paths,
      remoteDir: destination,
    });

    for (const result of results) {
      term.writeln(formatTransferMessage("upload", result));
    }
    finishTransferHud("Upload Complete", summarizeTransferResults(results));
  } catch (error) {
    finishTransferHud("Upload Failed", error.message, true);
    term.writeln(`upload failed: ${error.message}`);
  }
}

async function uploadBrowserFiles(files) {
  if (!files.length) {
    return;
  }

  if (!currentConfig || mode !== "shell") {
    term.writeln("\r\nupload skipped: connect with ssh first");
    return;
  }

  try {
    const destination = await resolveShellUploadTarget();
    let totalBytes = files.reduce((sum, file) => sum + (file.size || 0), 0);
    let preparedBytes = 0;
    showTransferHud("Preparing Upload", `${files.length} file(s) -> ${destination}`, 0);
    term.writeln(`\r\nuploading ${files.length} file(s) to ${destination}...`);
    const payloadFiles = [];
    for (const file of files) {
      payloadFiles.push({
        name: file.name,
        dataBase64: await fileToBase64(file),
      });
      preparedBytes += file.size || 0;
      if (totalBytes > 0) {
        showTransferHud(
          "Preparing Upload",
          `${file.name} (${formatBytes(preparedBytes)} / ${formatBytes(totalBytes)})`,
          (preparedBytes / totalBytes) * 100,
        );
      }
    }

    showTransferHud("Uploading", `${files.length} file(s) -> ${destination}`);
    const results = await call("sftp_upload_blobs", {
      config: currentConfig,
      files: payloadFiles,
      remoteDir: destination,
    });

    for (const result of results) {
      term.writeln(formatTransferMessage("upload", result));
    }
    finishTransferHud("Upload Complete", summarizeTransferResults(results));
  } catch (error) {
    finishTransferHud("Upload Failed", error.message, true);
    term.writeln(`upload failed: ${error.message}`);
  }
}

async function resolveShellUploadTarget() {
  if (shellId === null) {
    throw new Error("remote shell is not open");
  }

  const destination = await call("shell_pwd", { shellId });
  if (!destination) {
    throw new Error("remote shell cwd is empty");
  }

  return destination;
}

async function fileToBase64(file) {
  const buffer = await file.arrayBuffer();
  const bytes = new Uint8Array(buffer);
  const chunkSize = 0x8000;
  let binary = "";

  for (let index = 0; index < bytes.length; index += chunkSize) {
    const chunk = bytes.subarray(index, index + chunkSize);
    binary += String.fromCharCode(...chunk);
  }

  return btoa(binary);
}

function formatBytes(bytes) {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatTransferMessage(kind, result) {
  const total = formatBytes(result.totalBytes ?? result.bytes ?? 0);
  const transferred = formatBytes(result.bytes ?? 0);

  if (result.mode === "skipped") {
    return `${kind} skipped ${result.localPath} ${kind === "upload" ? "->" : "<-"} ${result.remotePath} (${total})`;
  }

  if (result.mode === "resumed") {
    if (kind === "upload") {
      return `resumed ${result.localPath} -> ${result.remotePath} (${transferred} transferred, ${total} total)`;
    }
    return `resumed ${result.remotePath} -> ${result.localPath} (${transferred} transferred, ${total} total)`;
  }

  if (kind === "upload") {
    return `uploaded ${result.localPath} -> ${result.remotePath} (${total})`;
  }
  return `downloaded ${result.remotePath} -> ${result.localPath} (${total})`;
}

function summarizeTransferResults(results) {
  if (!Array.isArray(results) || results.length === 0) {
    return "no files changed";
  }

  let resumed = 0;
  let skipped = 0;
  for (const result of results) {
    if (result.mode === "resumed") {
      resumed += 1;
    } else if (result.mode === "skipped") {
      skipped += 1;
    }
  }

  const parts = [`${results.length} file(s)`];
  if (resumed > 0) {
    parts.push(`${resumed} resumed`);
  }
  if (skipped > 0) {
    parts.push(`${skipped} skipped`);
  }
  return parts.join(" · ");
}

function downloadTransferHudTitle(result) {
  if (result.mode === "skipped") {
    return "Download Ready";
  }
  if (result.mode === "resumed") {
    return "Download Resumed";
  }
  return "Download Complete";
}

function installHostsUi() {
  hostsToggle.addEventListener("click", toggleHostsOverlay);
  hostsClose.addEventListener("click", closeHostsOverlay);
  hostsNew.addEventListener("click", toggleHostsForm);
  hostsBackdrop.addEventListener("click", closeHostsOverlay);
  hostsReset.addEventListener("click", resetHostsForm);
  saveCurrentHost.addEventListener("click", seedCurrentHost);
  hostsForm.addEventListener("submit", handleHostsSubmit);
  hostsList.addEventListener("click", handleHostsListClick);
}

function installPaletteUi() {
  paletteBackdrop.addEventListener("click", closePalette);
  paletteInput.addEventListener("input", () => {
    paletteActiveIndex = 0;
    renderPalette();
  });
  paletteInput.addEventListener("keydown", handlePaletteKeydown);
  paletteList.addEventListener("click", handlePaletteListClick);
}

function toggleHostsOverlay() {
  if (hostsOverlay.classList.contains("hidden")) {
    openHostsOverlay();
    return;
  }

  closeHostsOverlay();
}

function handleGlobalKeydown(event) {
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "t") {
    event.preventDefault();
    openPalette();
    return;
  }

  if ((event.metaKey || event.ctrlKey) && event.shiftKey && event.key.toLowerCase() === "h") {
    event.preventDefault();
    if (hostsOverlay.classList.contains("hidden")) {
      openHostsOverlay();
    } else {
      closeHostsOverlay();
    }
    return;
  }

  if (event.key === "Escape" && !hostsOverlay.classList.contains("hidden")) {
    event.preventDefault();
    closeHostsOverlay();
    return;
  }

  if (event.key === "Escape" && !paletteOverlay.classList.contains("hidden")) {
    event.preventDefault();
    closePalette();
  }
}

function openHostsOverlay() {
  closePalette();
  hostsOverlay.classList.remove("hidden");
  hostsOverlay.setAttribute("aria-hidden", "false");
  hostsToggle.setAttribute("aria-expanded", "true");
  hostsToggle.classList.add("is-open");
  renderHosts();
  syncHostsFormButton();
}

function closeHostsOverlay() {
  hostsOverlay.classList.add("hidden");
  hostsOverlay.setAttribute("aria-hidden", "true");
  hostsToggle.setAttribute("aria-expanded", "false");
  hostsToggle.classList.remove("is-open");
  term.focus();
}

function openPalette() {
  closeHostsOverlay();
  paletteOverlay.classList.remove("hidden");
  paletteOverlay.setAttribute("aria-hidden", "false");
  paletteInput.value = "";
  paletteActiveIndex = 0;
  renderPalette();
  paletteInput.focus();
  paletteInput.select();
}

function closePalette() {
  paletteOverlay.classList.add("hidden");
  paletteOverlay.setAttribute("aria-hidden", "true");
  paletteItems = [];
  paletteList.replaceChildren();
  term.focus();
}

function renderPalette() {
  paletteItems = buildPaletteItems({
    query: paletteInput.value,
    savedHosts,
    sessions,
  });

  if (paletteActiveIndex >= paletteItems.length) {
    paletteActiveIndex = Math.max(0, paletteItems.length - 1);
  }

  paletteList.replaceChildren();
  if (!paletteItems.length) {
    const empty = document.createElement("div");
    empty.className = "palette-empty";
    empty.textContent = "No hosts or sessions match this search.";
    paletteList.append(empty);
    return;
  }

  for (const [index, item] of paletteItems.entries()) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = `palette-item${index === paletteActiveIndex ? " active" : ""}`;
    button.dataset.index = String(index);

    const top = document.createElement("div");
    top.className = "palette-item-top";
    const title = document.createElement("div");
    title.className = "palette-item-title";
    title.textContent = item.title;
    const kind = document.createElement("div");
    kind.className = "palette-item-kind";
    kind.textContent = item.type === "session" ? "Session" : "Host";
    top.append(title, kind);

    const subtitle = document.createElement("div");
    subtitle.className = "palette-item-subtitle";
    subtitle.textContent = item.subtitle;

    const meta = document.createElement("div");
    meta.className = "palette-item-meta";
    meta.textContent =
      item.type === "session"
        ? item.connected
          ? item.active
            ? "Connected · Current"
            : "Connected"
          : "Offline"
        : findReusableSession(sessions, { hostId: item.hostId, command: item.command })
          ? "Open session available"
          : "Press Enter to open";

    button.append(top, subtitle, meta);
    paletteList.append(button);
  }
}

function handlePaletteKeydown(event) {
  if (event.key === "ArrowDown") {
    event.preventDefault();
    paletteActiveIndex = Math.min(paletteActiveIndex + 1, Math.max(0, paletteItems.length - 1));
    renderPalette();
    return;
  }

  if (event.key === "ArrowUp") {
    event.preventDefault();
    paletteActiveIndex = Math.max(paletteActiveIndex - 1, 0);
    renderPalette();
    return;
  }

  if (event.key === "Enter") {
    event.preventDefault();
    const item = paletteItems[paletteActiveIndex];
    if (item) {
      executePaletteItem(item);
    }
  }
}

function handlePaletteListClick(event) {
  const button = event.target.closest("button[data-index]");
  if (!button) {
    return;
  }

  const index = Number(button.dataset.index);
  const item = paletteItems[index];
  if (!item) {
    return;
  }

  paletteActiveIndex = index;
  executePaletteItem(item);
}

function executePaletteItem(item) {
  const action = resolvePaletteAction({
    item,
    sessions,
  });
  closePalette();
  if (!action) {
    return;
  }

  if (action.type === "switch") {
    setActiveSession(action.sessionId);
    return;
  }

  const host = savedHosts.find((savedHost) => savedHost.id === action.hostId);
  if (host) {
    connectSavedHost(host);
  }
}

function openHostsFormForCreate() {
  resetHostsForm();
  hostsForm.classList.remove("hidden");
  syncHostsFormButton();
  hostNameInput.focus();
}

function openHostsFormForEdit() {
  hostsForm.classList.remove("hidden");
  syncHostsFormButton();
}

function closeHostsForm() {
  hostsForm.classList.add("hidden");
  syncHostsFormButton();
}

function toggleHostsForm() {
  if (hostsForm.classList.contains("hidden")) {
    openHostsFormForCreate();
    return;
  }

  closeHostsForm();
}

function syncHostsFormButton() {
  hostsNew.textContent = hostsForm.classList.contains("hidden") ? "New Host" : "Hide Form";
}

function loadSavedHosts() {
  try {
    const raw = window.localStorage.getItem(hostsStorageKey);
    if (!raw) {
      return [];
    }

    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) {
      return [];
    }

    return parsed
      .filter((host) => typeof host?.name === "string" && typeof host?.command === "string")
      .map((host) => ({
        id: typeof host.id === "string" ? host.id : crypto.randomUUID(),
        name: host.name.trim(),
        command: host.command.trim(),
        password: typeof host.password === "string" ? host.password : "",
        passphrase: typeof host.passphrase === "string" ? host.passphrase : "",
        jumpCommand: typeof host.jumpCommand === "string" ? host.jumpCommand : "",
        jumpPassword: typeof host.jumpPassword === "string" ? host.jumpPassword : "",
        jumpPassphrase: typeof host.jumpPassphrase === "string" ? host.jumpPassphrase : "",
      }));
  } catch {
    return [];
  }
}

function persistSavedHosts() {
  window.localStorage.setItem(hostsStorageKey, JSON.stringify(savedHosts));
}

function renderHosts() {
  hostsList.replaceChildren();
  hostsCount.textContent = `${savedHosts.length} host${savedHosts.length === 1 ? "" : "s"}`;
  hostsToggleCount.textContent = String(savedHosts.length);
  hostsEmpty.hidden = savedHosts.length > 0;

  for (const host of savedHosts) {
    const card = document.createElement("article");
    card.className = "host-card";

    const top = document.createElement("div");
    top.className = "host-top";

    const copy = document.createElement("div");
    copy.className = "host-copy";
    const name = document.createElement("h2");
    name.className = "host-name";
    name.textContent = host.name;
    const command = document.createElement("p");
    command.className = "host-command";
    command.textContent = host.command;
    const meta = document.createElement("div");
    meta.className = "host-meta";
    meta.textContent = parseSshShortcut(host.command)
      ? describeHostCommand(host)
      : "Unsupported command format";
    copy.append(name, command, meta);

    const buttons = document.createElement("div");
    buttons.className = "host-buttons";
    buttons.append(
      createHostButton("Connect", "connect", host.id),
      createHostButton("Edit", "edit", host.id),
      createHostButton("Delete", "delete", host.id, "danger"),
    );

    top.append(copy, buttons);
    card.append(top);
    hostsList.append(card);
  }
}

function createHostButton(label, action, id, className = "") {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.dataset.action = action;
  button.dataset.hostId = id;
  if (className) {
    button.classList.add(className);
  }
  return button;
}

function handleHostsSubmit(event) {
  event.preventDefault();

  const name = hostNameInput.value.trim();
  const command = hostCommandInput.value.trim();
  const password = hostPasswordInput.value;
  const passphrase = hostPassphraseInput.value;
  const jumpCommand = hostJumpCommandInput.value.trim();
  const jumpPassword = hostJumpPasswordInput.value;
  const jumpPassphrase = hostJumpPassphraseInput.value;
  if (!name || !command) {
    return;
  }

  if (!parseSshShortcut(command)) {
    window.alert("Unsupported target SSH command.");
    return;
  }

  if (jumpCommand && !parseJumpInput(jumpCommand)) {
    window.alert("Unsupported jump / bastion SSH command.");
    return;
  }

  const id = hostIdInput.value || crypto.randomUUID();
  const existingIndex = savedHosts.findIndex((host) => host.id === id);
  const nextHost = {
    id,
    name,
    command,
    password,
    passphrase,
    jumpCommand,
    jumpPassword,
    jumpPassphrase,
  };

  if (existingIndex >= 0) {
    savedHosts.splice(existingIndex, 1, nextHost);
  } else {
    savedHosts.unshift(nextHost);
  }

  persistSavedHosts();
  renderHosts();
  resetHostsForm();
  closeHostsForm();
}

function handleHostsListClick(event) {
  const button = event.target.closest("button[data-action]");
  if (!button) {
    return;
  }

  const host = savedHosts.find((item) => item.id === button.dataset.hostId);
  if (!host) {
    return;
  }

  if (button.dataset.action === "connect") {
    closeHostsOverlay();
    connectSavedHost(host);
    return;
  }

  if (button.dataset.action === "edit") {
    openHostsFormForEdit();
    hostIdInput.value = host.id;
    hostNameInput.value = host.name;
    hostCommandInput.value = host.command;
    hostPasswordInput.value = host.password || "";
    hostPassphraseInput.value = host.passphrase || "";
    hostJumpCommandInput.value = host.jumpCommand || "";
    hostJumpPasswordInput.value = host.jumpPassword || "";
    hostJumpPassphraseInput.value = host.jumpPassphrase || "";
    hostNameInput.focus();
    hostNameInput.select();
    return;
  }

  if (button.dataset.action === "delete") {
    savedHosts = savedHosts.filter((item) => item.id !== host.id);
    persistSavedHosts();
    renderHosts();
    if (hostIdInput.value === host.id) {
      resetHostsForm();
    }
  }
}

function resetHostsForm() {
  hostIdInput.value = "";
  hostNameInput.value = "";
  hostCommandInput.value = "";
  hostPasswordInput.value = "";
  hostPassphraseInput.value = "";
  hostJumpCommandInput.value = "";
  hostJumpPasswordInput.value = "";
  hostJumpPassphraseInput.value = "";
}

function seedCurrentHost() {
  if (!currentConnectCommand || !currentConfig) {
    window.alert("There is no active SSH connection to save.");
    return;
  }

  openHostsFormForEdit();
  hostIdInput.value = "";
  hostNameInput.value = `${currentConfig.user}@${currentConfig.host}`;
  hostCommandInput.value = currentConnectCommand;
  hostPasswordInput.value = currentConfig.password || "";
  hostPassphraseInput.value = currentConfig.passphrase || "";
  if (currentConfig.jump) {
    hostJumpCommandInput.value = formatJumpCommand(currentConfig.jump);
    hostJumpPasswordInput.value = currentConfig.jump.password || "";
    hostJumpPassphraseInput.value = currentConfig.jump.passphrase || "";
  } else {
    hostJumpCommandInput.value = "";
    hostJumpPasswordInput.value = "";
    hostJumpPassphraseInput.value = "";
  }
  hostNameInput.focus();
  hostNameInput.select();
}

function describeHostCommand(host) {
  const target = parseSshShortcut(host.command);
  if (!target) {
    return host.command;
  }

  const auth = target.key
    ? `key ${target.key}${host.passphrase ? " + passphrase" : ""}`
    : host.password
      ? "password"
      : "agent/default key";

  const jump = resolveHostJumpConfig(host);
  const jumpLabel = jump ? ` via ${jump.user}@${jump.host}:${jump.port}` : "";
  return `${target.user}@${target.host}:${target.port} via ${auth}${jumpLabel}`;
}

async function connectSavedHost(host) {
  await connectWithCommand(host.command, {
    hostId: host.id,
    label: host.name,
    password: host.password || null,
    passphrase: host.passphrase || null,
    jump: resolveHostJumpConfig(host),
  });
}

function resolveHostJumpConfig(host) {
  const target = parseSshShortcut(host.command);
  const parsedJump = target?.jump || null;
  const explicitJump = parseJumpInput(host.jumpCommand || "");
  const jump = explicitJump || parsedJump;
  if (!jump) {
    return null;
  }

  return {
    host: jump.host,
    port: jump.port,
    user: jump.user,
    key: jump.key || null,
    password: host.jumpPassword || null,
    passphrase: host.jumpPassphrase || null,
  };
}

function formatJumpCommand(jump) {
  const portPart = jump.port && jump.port !== 22 ? ` -p ${jump.port}` : "";
  const keyPart = jump.key ? ` -i ${jump.key}` : "";
  return `ssh${portPart}${keyPart} ${jump.user}@${jump.host}`;
}
