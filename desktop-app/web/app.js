import { formatConnectFailure, shouldEchoLocalInterrupt } from "./session-state.js";
import { buildPaletteItems, resolvePaletteAction } from "./palette-search.js";
import { parseJumpInput, parseJumpSpec, parseSshShortcut } from "./ssh-command.js";
import { resolvePasteAction, shouldInterceptTerminalPaste } from "./paste-upload.js";
import {
  createSecretEntry,
  extractPlaintextSecrets,
  hasAnySecret,
  hostUsesKeychainSecrets,
  mergeHostWithSecrets,
  stripHostSecrets,
} from "./host-secrets.js";
import {
  createSudoAutofillState,
  shouldAutofillSudoPrompt,
  trackSudoUserInput,
} from "./sudo-autofill.js";
import {
  activateSession,
  appendSessionOutput,
  createSessionRecord,
  findReusableSession,
  updateSession,
} from "./session-registry.js";

const terminalShell = document.querySelector(".terminal-shell");
const terminalFrame = document.querySelector(".terminal-frame");
const transferHud = document.querySelector("#transfer-hud");
const transferTitle = document.querySelector("#transfer-title");
const transferDetail = document.querySelector("#transfer-detail");
const transferBar = document.querySelector("#transfer-bar");
const transferFill = document.querySelector("#transfer-fill");
const toastHud = document.querySelector("#toast-hud");
const toastTitle = document.querySelector("#toast-title");
const toastDetail = document.querySelector("#toast-detail");
const sessionTabs = document.querySelector("#session-tabs");
const updateBadge = document.querySelector("#update-badge");
const connectionBadge = document.querySelector("#connection-badge");
const aiControlToggle = document.querySelector("#ai-control-toggle");
const aiControlLabel = document.querySelector("#ai-control-label");
const mcpSetupToggle = document.querySelector("#mcp-setup-toggle");
const mcpOverlay = document.querySelector("#mcp-overlay");
const mcpBackdrop = document.querySelector("#mcp-backdrop");
const mcpClose = document.querySelector("#mcp-close");
const mcpClientsContainer = document.querySelector("#mcp-clients");
const mcpJsonCode = document.querySelector("#mcp-json-code");
const mcpTomlCode = document.querySelector("#mcp-toml-code");
const mcpCopyJson = document.querySelector("#mcp-copy-json");
const mcpCopyToml = document.querySelector("#mcp-copy-toml");
const hostsToggle = document.querySelector("#hosts-toggle");
const hostsToggleCount = document.querySelector("#hosts-toggle-count");
const paletteOverlay = document.querySelector("#palette-overlay");
const paletteBackdrop = document.querySelector("#palette-backdrop");
const paletteInput = document.querySelector("#palette-input");
const paletteHostForm = document.querySelector("#palette-host-form");
const paletteHostIdInput = document.querySelector("#palette-host-id");
const paletteFormBack = document.querySelector("#palette-form-back");
const paletteFormTitle = document.querySelector("#palette-form-title");
const paletteFormCancel = document.querySelector("#palette-form-cancel");
const paletteFormSaveOnly = document.querySelector("#palette-form-save-only");
const paletteFormSubmit = document.querySelector("#palette-form-submit");
const paletteHostNameInput = document.querySelector("#palette-host-name");
const paletteHostCommandField = document.querySelector("#palette-host-command-field");
const paletteHostCommandInput = document.querySelector("#palette-host-command");
const paletteHostPasswordInput = document.querySelector("#palette-host-password");
const paletteHostPassphraseInput = document.querySelector("#palette-host-passphrase");
const paletteHostSudoPasswordInput = document.querySelector("#palette-host-sudo-password");
const paletteHostJumpCommandInput = document.querySelector("#palette-host-jump-command");
const paletteHostJumpPasswordInput = document.querySelector("#palette-host-jump-password");
const paletteHostJumpPassphraseInput = document.querySelector("#palette-host-jump-passphrase");
const paletteList = document.querySelector("#palette-list");
const hostsStorageKey = "remote-forge.saved-hosts.v1";
const trustedHostsStorageKey = "remote-forge.trusted-hosts.v1";
const appTitle = "Vektor";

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
let trustedHosts = loadTrustedHosts();
let transferHudTimer = null;
let toastTimer = null;
let sessions = [];
let activeSessionId = null;
let currentStateLabel = "Ready";
let paletteItems = [];
let paletteActiveIndex = 0;
let paletteFormMode = "none"; // "none" | "quick-create" | "edit" | "duplicate"
let paletteEditingHostId = null;
let resizeTimer = null;
let lastSyncedCols = term.cols;
let lastSyncedRows = term.rows;
let keychainUnlocked = false;
let keychainSecrets = {};
let aiControlEnabled = false;
const sudoStates = new Map();

function getSudoState(sessionId) {
  let state = sudoStates.get(sessionId);
  if (!state) {
    state = createSudoAutofillState();
    sudoStates.set(sessionId, state);
  }
  return state;
}

setConnectionBadge("Ready");
writeLocalPrompt();
installShellEvents();
installAiControlUi();
installTransferHooks();
installShortcutDownloads();
installPaletteUi();
installSessionTabsUi();
updateHostsBadge();
renderSessionTabs();
migratePlaintextHostSecretsIfNeeded();

window.addEventListener("resize", handleWindowResize);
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

function handleWindowResize() {
  fitTerminal();
  if (resizeTimer !== null) {
    window.clearTimeout(resizeTimer);
  }
  resizeTimer = window.setTimeout(() => {
    resizeTimer = null;
    syncConnectedShellSizes();
  }, 80);
}

function syncConnectedShellSizes() {
  const cols = term.cols;
  const rows = term.rows;
  if (!cols || !rows || (cols === lastSyncedCols && rows === lastSyncedRows)) {
    return;
  }
  lastSyncedCols = cols;
  lastSyncedRows = rows;

  for (const session of sessions) {
    if (session.shellId != null && session.connected) {
      call("shell_resize", { shellId: session.shellId, cols, rows }).catch(() => {});
    }
  }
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
  call("shell_set_active", { shellId }).catch(() => {});
}

function installAiControlUi() {
  if (!aiControlToggle) {
    return;
  }

  aiControlToggle.addEventListener("click", async () => {
    try {
      aiControlEnabled = await call("set_ai_control_enabled", { enabled: !aiControlEnabled });
      renderAiControlState();
    } catch (error) {
      term.writeln(`\r\nAI control toggle failed: ${error.message}`);
    }
  });

  call("get_ai_control_enabled", {})
    .then((enabled) => {
      aiControlEnabled = Boolean(enabled);
      renderAiControlState();
    })
    .catch(() => {});

  installMcpSetupUi();
  installAutoUpdaterUi();
}

function installAutoUpdaterUi() {
  if (!updateBadge) {
    return;
  }

  let availableVersion = null;
  let installing = false;

  const listen = window.__TAURI__?.event?.listen;
  if (typeof listen === "function") {
    listen("update-progress", (event) => {
      const payload = event.payload || {};
      const downloaded = Number(payload.downloaded || 0);
      const total = Number(payload.total || 0);
      if (total > 0) {
        const pct = Math.min(100, Math.round((downloaded / total) * 100));
        updateBadge.textContent = `Updating ${pct}%`;
      } else {
        updateBadge.textContent = `Updating ${formatBytes(downloaded)}`;
      }
    }).catch(() => {});
  }

  updateBadge.addEventListener("click", async () => {
    if (installing || !availableVersion) {
      return;
    }
    installing = true;
    updateBadge.disabled = true;
    updateBadge.textContent = "Downloading...";
    try {
      await call("install_app_update", {});
    } catch (error) {
      installing = false;
      updateBadge.disabled = false;
      updateBadge.textContent = `Update v${availableVersion}`;
      window.alert(`Update failed: ${error.message || error}`);
    }
  });

  window.setTimeout(async () => {
    try {
      const info = await call("check_app_update", {});
      if (info?.version) {
        availableVersion = info.version;
        updateBadge.textContent = `Update v${info.version}`;
        updateBadge.title = `Click to update from v${info.currentVersion} to v${info.version}`;
        updateBadge.classList.remove("hidden");
      }
    } catch {
      // Silent ignore when offline or before first GitHub Release is published.
    }
  }, 3000);
}

function installMcpSetupUi() {
  if (!mcpSetupToggle || !mcpOverlay) {
    return;
  }

  mcpSetupToggle.addEventListener("click", openMcpOverlay);
  mcpBackdrop?.addEventListener("click", closeMcpOverlay);
  mcpClose?.addEventListener("click", closeMcpOverlay);

  mcpCopyJson?.addEventListener("click", () => {
    copySnippetWithFeedback(mcpJsonCode?.textContent || "", mcpCopyJson, "Copy JSON");
  });
  mcpCopyToml?.addEventListener("click", () => {
    copySnippetWithFeedback(mcpTomlCode?.textContent || "", mcpCopyToml, "Copy TOML");
  });

  mcpClientsContainer?.addEventListener("click", async (event) => {
    const button = event.target.closest("button[data-mcp-client]");
    if (!button) {
      return;
    }
    const client = button.dataset.mcpClient;
    button.disabled = true;
    button.textContent = "Saving...";
    try {
      const info = await call("install_mcp_client", { client });
      renderMcpSetupInfo(info);
    } catch (error) {
      window.alert(`Failed to configure ${client}: ${error.message || error}`);
      button.disabled = false;
      button.textContent = "Connect";
    }
  });
}

async function openMcpOverlay() {
  closePalette();
  mcpOverlay.classList.remove("hidden");
  mcpOverlay.setAttribute("aria-hidden", "false");
  try {
    const info = await call("get_mcp_setup_info", {});
    renderMcpSetupInfo(info);
  } catch (error) {
    if (mcpJsonCode) {
      mcpJsonCode.textContent = `Error: ${error.message || error}`;
    }
  }
}

function closeMcpOverlay() {
  if (!mcpOverlay || mcpOverlay.classList.contains("hidden")) {
    return;
  }
  mcpOverlay.classList.add("hidden");
  mcpOverlay.setAttribute("aria-hidden", "true");
  term.focus();
}

function renderMcpSetupInfo(info) {
  if (!info) {
    return;
  }
  if (mcpJsonCode) {
    mcpJsonCode.textContent = info.jsonSnippet || "";
  }
  if (mcpTomlCode) {
    mcpTomlCode.textContent = info.tomlSnippet || "";
  }
  if (!mcpClientsContainer) {
    return;
  }

  mcpClientsContainer.replaceChildren();
  for (const client of info.clients || []) {
    const card = document.createElement("div");
    card.className = `mcp-client-card${client.configured ? " is-configured" : ""}`;

    const meta = document.createElement("div");
    meta.className = "mcp-client-meta";
    const name = document.createElement("div");
    name.className = "mcp-client-name";
    name.textContent = client.name;
    const status = document.createElement("div");
    status.className = "mcp-client-status";
    status.textContent = client.configured ? "Configured · Ready" : "Not configured";
    meta.append(name, status);

    const button = document.createElement("button");
    button.type = "button";
    button.className = "palette-inline-btn";
    button.dataset.mcpClient = client.id;
    button.textContent = client.configured ? "Re-sync" : "Connect";

    card.append(meta, button);
    mcpClientsContainer.append(card);
  }
}

async function copySnippetWithFeedback(text, button, defaultLabel) {
  if (!text) {
    return;
  }
  try {
    await navigator.clipboard.writeText(text);
    button.textContent = "Copied!";
    window.setTimeout(() => {
      button.textContent = defaultLabel;
    }, 1500);
  } catch {
    button.textContent = "Copy Failed";
    window.setTimeout(() => {
      button.textContent = defaultLabel;
    }, 1500);
  }
}

function renderAiControlState() {
  if (!aiControlToggle || !aiControlLabel) {
    return;
  }
  aiControlToggle.classList.toggle("is-enabled", aiControlEnabled);
  aiControlToggle.setAttribute("aria-pressed", String(aiControlEnabled));
  aiControlLabel.textContent = aiControlEnabled ? "AI On" : "AI Off";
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
  renderSessionTabs();
}

function showToast(title, detail = "", tone = "success") {
  if (!toastHud || !toastTitle || !toastDetail) {
    return;
  }
  if (toastTimer !== null) {
    window.clearTimeout(toastTimer);
    toastTimer = null;
  }
  toastTitle.textContent = title;
  toastDetail.textContent = detail;
  toastHud.className = `toast-hud ${tone}`;
  toastTimer = window.setTimeout(() => {
    toastHud.classList.add("hidden");
    toastTimer = null;
  }, 2400);
}

function installSessionTabsUi() {
  if (!sessionTabs) {
    return;
  }
  sessionTabs.addEventListener("click", async (event) => {
    const closeBtn = event.target.closest("button[data-session-action='close']");
    if (closeBtn) {
      event.stopPropagation();
      await closeSession(closeBtn.dataset.sessionId);
      return;
    }
    const tabBtn = event.target.closest("button[data-session-action='activate']");
    if (tabBtn) {
      setActiveSession(tabBtn.dataset.sessionId);
    }
  });
}

function renderSessionTabs() {
  if (!sessionTabs) {
    return;
  }
  sessionTabs.replaceChildren();
  if (!sessions.length) {
    return;
  }

  for (const session of sessions) {
    const item = document.createElement("div");
    item.className = `session-tab-item${session.id === activeSessionId ? " active" : ""}`;

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = [
      "session-tab",
      session.connected ? "connected" : "",
      session.connecting ? "connecting" : "",
      session.failed ? "failed" : "",
    ]
      .filter(Boolean)
      .join(" ");
    btn.dataset.sessionAction = "activate";
    btn.dataset.sessionId = session.id;
    btn.title = session.command;

    const dot = document.createElement("span");
    dot.className = "session-tab-dot";
    const title = document.createElement("span");
    title.className = "session-tab-title";
    title.textContent = session.title;
    btn.append(dot, title);

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "session-tab-close";
    closeBtn.dataset.sessionAction = "close";
    closeBtn.dataset.sessionId = session.id;
    closeBtn.title = `Close ${session.title} (⌘W)`;
    closeBtn.setAttribute("aria-label", `Close ${session.title}`);
    closeBtn.textContent = "×";

    item.append(btn, closeBtn);
    sessionTabs.append(item);
  }
}

async function closeSession(sessionId) {
  const session = sessions.find((item) => item.id === sessionId);
  if (!session) {
    return;
  }

  if (session.shellId != null) {
    try {
      await call("shell_close", { shellId: session.shellId });
    } catch (error) {
      showToast("Session closed locally", error.message, "warning");
    }
  }

  sudoStates.delete(sessionId);
  const remaining = sessions.filter((item) => item.id !== sessionId);
  if (activeSessionId === sessionId) {
    activeSessionId = remaining[0]?.id ?? null;
  }
  replaceSessions(activateSession(remaining, activeSessionId));
  renderActiveSession();
  if (!paletteOverlay.classList.contains("hidden")) {
    renderPalette();
  }
  showToast("Session closed", session.title);
}

function loadTrustedHosts() {
  try {
    const raw = window.localStorage.getItem(trustedHostsStorageKey);
    if (!raw) {
      return {};
    }
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return {};
    }
    return Object.fromEntries(
      Object.entries(parsed).filter(
        ([key, value]) => typeof key === "string" && typeof value === "string" && key.includes(":"),
      ),
    );
  } catch {
    return {};
  }
}

function persistTrustedHosts() {
  window.localStorage.setItem(trustedHostsStorageKey, JSON.stringify(trustedHosts));
}

function trustedHostKey(host, port) {
  return `${host}:${port}`;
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
  const invoke = window.__TAURI__?.core?.invoke;
  if (typeof invoke !== "function") {
    throw new Error("Tauri runtime invoke is unavailable");
  }

  try {
    return await invoke(command, args ?? {});
  } catch (error) {
    if (error instanceof Error) {
      throw error;
    }
    throw new Error(typeof error === "string" ? error : String(error));
  }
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
    openPalette();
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

  const targetKey = trustedHostKey(target.host, target.port);
  const pinnedHostKey = trustedHosts[targetKey] || null;
  const config = {
    host: target.host,
    port: target.port,
    user: target.user,
    password: overrides.password ?? null,
    key: target.key ?? null,
    passphrase: overrides.passphrase ?? null,
    hostKeySha256: pinnedHostKey,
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
    sudoPassword: overrides.sudoPassword || overrides.password || null,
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
    if (info.hostKeySha256 && !pinnedHostKey) {
      trustedHosts[targetKey] = info.hostKeySha256;
      persistTrustedHosts();
    }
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

  const session = sessions.find((item) => item.id === sessionId);
  const result = await call("shell_open", {
    config,
    cols: term.cols,
    rows: term.rows,
    title: session?.title || null,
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

  trackSudoUserInput(getSudoState(session.id), input);

  try {
    await call("shell_write", { shellId: session.shellId, input });
  } catch (error) {
    appendToSessionOutput(session.id, `\r\nerror: ${error.message}\r\n`);
    patchSession(session.id, { connected: false, connecting: false, failed: true, shellId: null });
    syncActiveSessionGlobals();
  }
}

async function installShellEvents() {
  const listen = window.__TAURI__?.event?.listen;
  if (typeof listen !== "function") {
    return;
  }

  await listen("shell-output", (event) => {
    const payload = event.payload || {};
    if (payload.shellId == null || !payload.data) {
      return;
    }
    const session = sessions.find((item) => item.shellId === payload.shellId);
    if (session) {
      appendToSessionOutput(session.id, payload.data);
      if (
        session.sudoPassword &&
        shouldAutofillSudoPrompt(getSudoState(session.id), payload.data, {
          password: session.sudoPassword,
        })
      ) {
        call("shell_write", {
          shellId: session.shellId,
          input: `${session.sudoPassword}\r`,
        }).catch(() => {});
      }
    }
  });

  await listen("shell-closed", (event) => {
    const payload = event.payload || {};
    if (payload.shellId == null) {
      return;
    }
    const session = sessions.find((item) => item.shellId === payload.shellId);
    if (!session) {
      return;
    }

    const suffix = payload.reason ? `: ${payload.reason}` : "";
    appendToSessionOutput(session.id, `\r\nshell closed${suffix}\r\n`);
    patchSession(session.id, {
      shellId: null,
      connected: false,
      connecting: false,
      failed: Boolean(payload.reason),
    });
    syncActiveSessionGlobals();
  });

  await listen("transfer-progress", (event) => {
    const payload = event.payload || {};
    const total = Number(payload.totalBytes || 0);
    const transferred = Number(payload.transferredBytes || 0);
    const speed = Number(payload.speedBytesPerSec || 0);
    const percent = total > 0 ? Math.min(100, (transferred / total) * 100) : null;
    const verb = payload.kind === "download" ? "Downloading" : "Uploading";
    const speedText = speed > 0 ? ` · ${formatBytes(speed)}/s` : "";
    const detail = total > 0
      ? `${payload.fileName || "file"} (${formatBytes(transferred)} / ${formatBytes(total)}${speedText})`
      : `${payload.fileName || "file"} (${formatBytes(transferred)}${speedText})`;
    showTransferHud(verb, detail, percent);
  });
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
  document.addEventListener("paste", handlePaste, true);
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
  if (
    !shouldInterceptTerminalPaste({
      hostsOverlayHidden: true,
      paletteOverlayHidden: paletteOverlay.classList.contains("hidden"),
      target: event.target,
    })
  ) {
    return;
  }

  const fallbackText = event.clipboardData?.getData("text/plain") || "";
  const fallbackFiles = Array.from(event.clipboardData?.files || []);

  event.preventDefault();
  event.stopImmediatePropagation();

  let nativePaths = [];
  try {
    nativePaths = await call("clipboard_file_paths", {});
  } catch {
    nativePaths = [];
  }

  const action = resolvePasteAction({
    nativePaths,
    browserFiles: fallbackFiles,
    text: fallbackText,
  });

  if (action.type === "upload-paths") {
    await uploadLocalPaths(action.paths);
    return;
  }

  if (action.type === "upload-blobs") {
    await uploadBrowserFiles(action.files);
    return;
  }

  if (action.type === "paste-text") {
    term.paste(action.text);
  }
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

function installPaletteUi() {
  hostsToggle.addEventListener("click", togglePalette);
  paletteBackdrop.addEventListener("click", closePalette);
  paletteInput.addEventListener("input", () => {
    paletteActiveIndex = 0;
    syncPaletteHostFormVisibility();
    renderPalette();
  });
  paletteInput.addEventListener("keydown", handlePaletteKeydown);
  paletteList.addEventListener("click", handlePaletteListClick);
  paletteHostForm.addEventListener("submit", handlePaletteHostSubmit);
  paletteFormBack.addEventListener("click", cancelPaletteHostForm);
  paletteFormCancel.addEventListener("click", cancelPaletteHostForm);
  paletteFormSaveOnly.addEventListener("click", () => {
    saveAndMaybeConnectPaletteHost({ shouldConnect: false });
  });
}

function togglePalette() {
  if (paletteOverlay.classList.contains("hidden")) {
    openPalette();
    return;
  }

  closePalette();
}

function handleGlobalKeydown(event) {
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "t") {
    event.preventDefault();
    togglePalette();
    return;
  }

  if (event.metaKey && !event.ctrlKey && !event.altKey && event.key.toLowerCase() === "w") {
    if (activeSessionId) {
      event.preventDefault();
      closeSession(activeSessionId);
      return;
    }
  }

  if ((event.metaKey || event.ctrlKey) && event.shiftKey && event.key.toLowerCase() === "h") {
    event.preventDefault();
    togglePalette();
    return;
  }

  if (event.key === "Escape" && mcpOverlay && !mcpOverlay.classList.contains("hidden")) {
    event.preventDefault();
    closeMcpOverlay();
    return;
  }

  if (event.key === "Escape" && !paletteOverlay.classList.contains("hidden")) {
    event.preventDefault();
    if (paletteFormMode === "edit" || paletteFormMode === "duplicate") {
      cancelPaletteHostForm();
      return;
    }
    closePalette();
  }
}

function openPalette() {
  closeMcpOverlay();
  paletteOverlay.classList.remove("hidden");
  paletteOverlay.setAttribute("aria-hidden", "false");
  hostsToggle.classList.add("is-open");
  paletteInput.value = "";
  paletteActiveIndex = 0;
  resetPaletteHostForm();
  renderPalette();
  paletteInput.focus();
  paletteInput.select();
}

function closePalette() {
  paletteOverlay.classList.add("hidden");
  paletteOverlay.setAttribute("aria-hidden", "true");
  hostsToggle.classList.remove("is-open");
  paletteItems = [];
  resetPaletteHostForm();
  paletteList.replaceChildren();
  term.focus();
}

function resetPaletteHostForm() {
  paletteFormMode = "none";
  paletteEditingHostId = null;
  paletteHostIdInput.value = "";
  paletteHostNameInput.value = "";
  paletteHostCommandInput.value = "";
  paletteHostPasswordInput.value = "";
  paletteHostPassphraseInput.value = "";
  paletteHostSudoPasswordInput.value = "";
  paletteHostJumpCommandInput.value = "";
  paletteHostJumpPasswordInput.value = "";
  paletteHostJumpPassphraseInput.value = "";
  paletteHostForm.classList.remove("is-page");
  paletteHostForm.classList.add("hidden");
  paletteFormBack.classList.add("hidden");
  paletteHostCommandField.classList.add("hidden");
  paletteFormSaveOnly.classList.add("hidden");
  paletteInput.classList.remove("hidden");
  paletteList.classList.remove("hidden");
}

function cancelPaletteHostForm() {
  resetPaletteHostForm();
  renderPalette();
  paletteInput.focus();
}

function syncPaletteHostFormVisibility() {
  if (paletteFormMode === "edit" || paletteFormMode === "duplicate") {
    paletteFormTitle.textContent =
      paletteFormMode === "edit"
        ? "Edit Host · Syncs to Keychain"
        : "Duplicate Host · Adjust IP or Name";
    paletteFormSubmit.textContent =
      paletteFormMode === "edit" ? "Save & Connect" : "Create & Connect";
    paletteFormSaveOnly.textContent = paletteFormMode === "edit" ? "Save" : "Create Host";
    paletteHostForm.classList.add("is-page");
    paletteHostForm.classList.remove("hidden");
    paletteFormBack.classList.remove("hidden");
    paletteHostCommandField.classList.remove("hidden");
    paletteFormSaveOnly.classList.remove("hidden");
    paletteInput.classList.add("hidden");
    paletteList.classList.add("hidden");
    return;
  }

  paletteHostForm.classList.remove("is-page");
  paletteFormBack.classList.add("hidden");
  paletteHostCommandField.classList.add("hidden");
  paletteFormSaveOnly.classList.add("hidden");
  paletteInput.classList.remove("hidden");
  paletteList.classList.remove("hidden");

  const trimmed = paletteInput.value.trim();
  const parsed = trimmed ? parseSshShortcut(trimmed) : null;
  const hasExact = Boolean(
    parsed && savedHosts.some((host) => String(host.command || "").trim() === trimmed),
  );

  if (parsed && !hasExact) {
    paletteFormMode = "quick-create";
    paletteFormTitle.textContent = `New Host (${parsed.user}@${parsed.host}) · Auto-save to Keychain`;
    paletteFormSubmit.textContent = "Save & Connect";
    if (!paletteHostNameInput.value.trim()) {
      paletteHostNameInput.placeholder = `${parsed.user}@${parsed.host}`;
    }
    paletteHostForm.classList.remove("hidden");
  } else {
    paletteFormMode = "none";
    paletteHostForm.classList.add("hidden");
  }
}

function createPaletteIconButton({ action, hostId, title, svgPath, danger = false }) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = danger ? "palette-icon-btn danger" : "palette-icon-btn";
  button.title = title;
  button.setAttribute("aria-label", title);
  button.dataset.paletteAction = action;
  button.dataset.hostId = hostId;
  button.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true">${svgPath}</svg>`;
  return button;
}

const ICON_DUPLICATE =
  '<rect x="5.5" y="5.5" width="7.5" height="7.5" rx="1.5" /><path d="M10.5 5.5V3.5A1.5 1.5 0 0 0 9 2H3.5A1.5 1.5 0 0 0 2 3.5V9a1.5 1.5 0 0 0 1.5 1.5h2" />';
const ICON_EDIT =
  '<path d="M11.3 2.7a1.5 1.5 0 0 1 2.1 2.1L6.2 12l-3.2.8.8-3.2 7.5-6.9Z" />';
const ICON_DELETE =
  '<path d="M2.8 4.2h10.4" /><path d="M6.2 2.5h3.6" /><path d="M4.5 4.2l.6 8.3a1.2 1.2 0 0 0 1.2 1.1h3.4a1.2 1.2 0 0 0 1.2-1.1l.6-8.3" /><path d="M6.8 6.8v4.2M9.2 6.8v4.2" />';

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
    empty.textContent = "No hosts match. Type an ssh command (e.g. ssh user@host) to connect & save.";
    paletteList.append(empty);
    return;
  }

  for (const [index, item] of paletteItems.entries()) {
    const row = document.createElement("div");
    row.setAttribute("role", "button");
    row.tabIndex = 0;
    row.className = `palette-item${index === paletteActiveIndex ? " active" : ""}`;
    row.dataset.index = String(index);

    const top = document.createElement("div");
    top.className = "palette-item-top";
    const title = document.createElement("div");
    title.className = "palette-item-title";
    title.textContent = item.title;

    const right = document.createElement("div");
    right.className = "palette-item-right";
    const kind = document.createElement("div");
    kind.className = "palette-item-kind";
    kind.textContent =
      item.type === "create" ? "New" : item.type === "session" ? "Session" : "Host";
    right.append(kind);

    if (item.type === "session") {
      right.append(
        createPaletteIconButton({
          action: "close-session",
          hostId: item.id,
          title: "Close session (⌘W)",
          svgPath: ICON_DELETE,
          danger: true,
        }),
      );
    }

    if (item.type === "host") {
      right.append(
        createPaletteIconButton({
          action: "duplicate-host",
          hostId: item.hostId,
          title: "Duplicate host",
          svgPath: ICON_DUPLICATE,
        }),
        createPaletteIconButton({
          action: "edit-host",
          hostId: item.hostId,
          title: "Edit host",
          svgPath: ICON_EDIT,
        }),
        createPaletteIconButton({
          action: "delete-host",
          hostId: item.hostId,
          title: "Delete host",
          svgPath: ICON_DELETE,
          danger: true,
        }),
      );
    }

    top.append(title, right);

    const subtitle = document.createElement("div");
    subtitle.className = "palette-item-subtitle";
    subtitle.textContent = item.subtitle;

    const jump = item.jumpDetail ? document.createElement("div") : null;
    if (jump) {
      jump.className = "palette-item-jump";
      jump.textContent = `↳ Jump ${item.jumpDetail}`;
    }

    const meta = document.createElement("div");
    meta.className = "palette-item-meta";
    meta.textContent =
      item.type === "create"
        ? "Press Enter to auto-save (Keychain) & connect"
        : item.type === "session"
          ? item.connected
            ? item.active
              ? "Connected · Current"
              : "Connected"
            : "Offline"
          : findReusableSession(sessions, { hostId: item.hostId, command: item.command })
            ? "Open session available"
            : "Press Enter to open";

    if (jump) {
      row.append(top, subtitle, jump, meta);
    } else {
      row.append(top, subtitle, meta);
    }
    paletteList.append(row);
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

async function handlePaletteListClick(event) {
  const actionBtn = event.target.closest("button[data-palette-action]");
  if (actionBtn) {
    event.stopPropagation();
    const hostId = actionBtn.dataset.hostId;
    const action = actionBtn.dataset.paletteAction;
    if (action === "close-session") {
      await closeSession(hostId);
      return;
    }
    if (action === "delete-host") {
      await deleteSavedHostById(hostId);
      return;
    }
    if (action === "edit-host") {
      await openHostEditorPage(hostId, "edit");
      return;
    }
    if (action === "duplicate-host") {
      await openHostEditorPage(hostId, "duplicate");
      return;
    }
    return;
  }

  const row = event.target.closest("[data-index]");
  if (!row) {
    return;
  }

  const index = Number(row.dataset.index);
  const item = paletteItems[index];
  if (!item) {
    return;
  }

  paletteActiveIndex = index;
  await executePaletteItem(item);
}

async function executePaletteItem(item) {
  const action = resolvePaletteAction({
    item,
    sessions,
  });
  if (!action) {
    closePalette();
    return;
  }

  if (action.type === "create") {
    await saveAndMaybeConnectPaletteHost({ shouldConnect: true });
    return;
  }

  closePalette();

  if (action.type === "switch") {
    setActiveSession(action.sessionId);
    return;
  }

  const host = savedHosts.find((savedHost) => savedHost.id === action.hostId);
  if (host) {
    await connectSavedHost(host);
  }
}

async function openHostEditorPage(hostId, targetMode) {
  const host = savedHosts.find((item) => item.id === hostId);
  if (!host) {
    return;
  }

  let resolvedHost = host;
  if (hostUsesKeychainSecrets(host) && !hasAnySecret(createSecretEntry(host))) {
    try {
      const reason =
        targetMode === "duplicate"
          ? `Unlock credentials to duplicate ${host.name}`
          : `Unlock credentials to edit ${host.name}`;
      const secrets = await ensureKeychainUnlocked(reason);
      resolvedHost = mergeHostWithSecrets(host, secrets[host.id]);
    } catch (error) {
      window.alert(`Unlock canceled: ${error.message || error}`);
      return;
    }
  }

  paletteFormMode = targetMode;
  paletteEditingHostId = targetMode === "edit" ? resolvedHost.id : null;
  paletteHostIdInput.value = targetMode === "edit" ? resolvedHost.id : "";
  paletteHostNameInput.value =
    targetMode === "duplicate" ? `${resolvedHost.name} (Copy)` : resolvedHost.name;
  paletteHostCommandInput.value = resolvedHost.command;
  paletteHostPasswordInput.value = resolvedHost.password || "";
  paletteHostPassphraseInput.value = resolvedHost.passphrase || "";
  paletteHostSudoPasswordInput.value = resolvedHost.sudoPassword || "";
  paletteHostJumpCommandInput.value = resolvedHost.jumpCommand || "";
  paletteHostJumpPasswordInput.value = resolvedHost.jumpPassword || "";
  paletteHostJumpPassphraseInput.value = resolvedHost.jumpPassphrase || "";
  syncPaletteHostFormVisibility();

  if (targetMode === "duplicate") {
    paletteHostCommandInput.focus();
    paletteHostCommandInput.setSelectionRange(
      paletteHostCommandInput.value.length,
      paletteHostCommandInput.value.length,
    );
  } else {
    paletteHostNameInput.focus();
    paletteHostNameInput.select();
  }
}

async function handlePaletteHostSubmit(event) {
  event.preventDefault();
  await saveAndMaybeConnectPaletteHost({ shouldConnect: true });
}

async function saveAndMaybeConnectPaletteHost({ shouldConnect }) {
  const isPageMode = paletteFormMode === "edit" || paletteFormMode === "duplicate";
  const command = (isPageMode ? paletteHostCommandInput.value : paletteInput.value).trim();
  const parsed = parseSshShortcut(command);
  if (!parsed) {
    window.alert("Unsupported target SSH command.");
    return;
  }

  const jumpCommand = paletteHostJumpCommandInput.value.trim();
  if (jumpCommand && !parseJumpInput(jumpCommand)) {
    window.alert("Unsupported jump / bastion SSH command.");
    return;
  }

  const name = paletteHostNameInput.value.trim() || `${parsed.user}@${parsed.host}`;
  const id = paletteHostIdInput.value || crypto.randomUUID();
  const existingIndex = savedHosts.findIndex((host) => host.id === id);
  const secretEntry = createSecretEntry({
    password: paletteHostPasswordInput.value,
    passphrase: paletteHostPassphraseInput.value,
    sudoPassword: paletteHostSudoPasswordInput.value,
    jumpPassword: paletteHostJumpPasswordInput.value,
    jumpPassphrase: paletteHostJumpPassphraseInput.value,
  });

  let nextHost;
  try {
    const currentMap = keychainUnlocked
      ? { ...keychainSecrets }
      : await call("keychain_load_secrets", {});
    if (hasAnySecret(secretEntry)) {
      currentMap[id] = secretEntry;
    } else {
      delete currentMap[id];
    }
    await call("keychain_save_secrets", { secrets: currentMap });
    if (keychainUnlocked) {
      keychainSecrets = currentMap;
    }
    nextHost = stripHostSecrets(
      {
        id,
        name,
        command,
        jumpCommand,
      },
      secretEntry,
    );
  } catch (error) {
    window.alert(`Failed to save credentials to Keychain: ${error.message || error}`);
    return;
  }

  if (existingIndex >= 0) {
    savedHosts.splice(existingIndex, 1, nextHost);
  } else {
    savedHosts.unshift(nextHost);
  }

  persistSavedHosts();
  updateHostsBadge();

  if (shouldConnect) {
    const hostToConnect = mergeHostWithSecrets(nextHost, secretEntry);
    closePalette();
    await connectSavedHost(hostToConnect);
    return;
  }

  resetPaletteHostForm();
  paletteInput.value = "";
  renderPalette();
  paletteInput.focus();
}

async function deleteSavedHostById(hostId) {
  const host = savedHosts.find((item) => item.id === hostId);
  if (!host) {
    return;
  }

  savedHosts = savedHosts.filter((item) => item.id !== host.id);
  persistSavedHosts();
  updateHostsBadge();

  if (paletteEditingHostId === host.id) {
    resetPaletteHostForm();
    paletteInput.value = "";
  }
  renderPalette();

  try {
    const currentMap = keychainUnlocked
      ? { ...keychainSecrets }
      : await call("keychain_load_secrets", {});
    if (host.id in currentMap) {
      delete currentMap[host.id];
      await call("keychain_save_secrets", { secrets: currentMap });
      if (keychainUnlocked) {
        keychainSecrets = currentMap;
      }
    }
  } catch {
    // Ignore keychain cleanup failures when deleting a host entry.
  }
}

function updateHostsBadge() {
  hostsToggleCount.textContent = String(savedHosts.length);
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
      .map((host) => {
        const base = {
          id: typeof host.id === "string" ? host.id : crypto.randomUUID(),
          name: host.name.trim(),
          command: host.command.trim(),
          jumpCommand: typeof host.jumpCommand === "string" ? host.jumpCommand : "",
          hasPassword: Boolean(host.hasPassword || host.password),
          hasPassphrase: Boolean(host.hasPassphrase || host.passphrase),
          hasSudoPassword: Boolean(host.hasSudoPassword || host.sudoPassword),
          hasJumpPassword: Boolean(host.hasJumpPassword || host.jumpPassword),
          hasJumpPassphrase: Boolean(host.hasJumpPassphrase || host.jumpPassphrase),
        };
        if (
          host.password ||
          host.passphrase ||
          host.sudoPassword ||
          host.jumpPassword ||
          host.jumpPassphrase
        ) {
          return {
            ...base,
            password: typeof host.password === "string" ? host.password : "",
            passphrase: typeof host.passphrase === "string" ? host.passphrase : "",
            sudoPassword: typeof host.sudoPassword === "string" ? host.sudoPassword : "",
            jumpPassword: typeof host.jumpPassword === "string" ? host.jumpPassword : "",
            jumpPassphrase: typeof host.jumpPassphrase === "string" ? host.jumpPassphrase : "",
          };
        }
        return base;
      });
  } catch {
    return [];
  }
}

function persistSavedHosts() {
  window.localStorage.setItem(hostsStorageKey, JSON.stringify(savedHosts));
}

async function migratePlaintextHostSecretsIfNeeded() {
  const { hasPlaintext, secretsToMigrate, sanitizedHosts } = extractPlaintextSecrets(savedHosts);
  if (!hasPlaintext) {
    return;
  }

  try {
    const existing = await call("keychain_load_secrets", {});
    const merged = { ...existing, ...secretsToMigrate };
    await call("keychain_save_secrets", { secrets: merged });
    savedHosts = sanitizedHosts;
    persistSavedHosts();
    updateHostsBadge();
  } catch (error) {
    console.warn("keychain migration skipped:", error);
  }
}

async function ensureKeychainUnlocked(reason) {
  if (keychainUnlocked) {
    return keychainSecrets;
  }

  const verified = await call("authenticate_touch_id", { reason });
  if (!verified) {
    throw new Error("Touch ID verification canceled");
  }

  keychainSecrets = await call("keychain_load_secrets", {});
  keychainUnlocked = true;
  return keychainSecrets;
}

async function connectSavedHost(host) {
  let resolvedHost = host;
  if (hostUsesKeychainSecrets(host) && !hasAnySecret(createSecretEntry(host))) {
    try {
      const secrets = await ensureKeychainUnlocked(`Unlock SSH credentials for ${host.name}`);
      resolvedHost = mergeHostWithSecrets(host, secrets[host.id]);
    } catch (error) {
      term.writeln(`\r\nunlock canceled: ${error.message || error}`);
      writeLocalPrompt();
      return;
    }
  }

  await connectWithCommand(resolvedHost.command, {
    hostId: resolvedHost.id,
    label: resolvedHost.name,
    password: resolvedHost.password || null,
    passphrase: resolvedHost.passphrase || null,
    sudoPassword: resolvedHost.sudoPassword || resolvedHost.password || null,
    jump: resolveHostJumpConfig(resolvedHost),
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
