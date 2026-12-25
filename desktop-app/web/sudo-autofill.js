const ANSI_ESCAPE_RE = /\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])/g;
const EXPLICIT_SUDO_PROMPT_RE =
  /(?:\[sudo\]\s*password\s+for\s+[^:\r\n]+:\s*|\[sudo\]\s*[^：:\r\n]+\s*的密码[：:]\s*)$/i;
const GENERIC_PASSWORD_PROMPT_RE = /(?:^|\n)\s*password[：:]\s*$/i;
const SUDO_FAILURE_RE = /(?:sorry,\s*try again|incorrect password|对不起，请重试|密码错误)/i;
const SUDO_COMMAND_RE = /(?:^|[;&|]\s*)sudo(?:\s|$)/;

const SUDO_COMMAND_WINDOW_MS = 15_000;
const AUTOFILL_COOLDOWN_MS = 2_500;

export function stripAnsi(text) {
  return String(text || "").replace(ANSI_ESCAPE_RE, "");
}

export function createSudoAutofillState() {
  return {
    inputBuffer: "",
    outputTail: "",
    lastSudoCommandAt: 0,
    lastAutofillAt: 0,
    blockedUntilNextCommand: false,
  };
}

export function trackSudoUserInput(state, data, now = Date.now()) {
  if (!state || typeof data !== "string") {
    return;
  }

  for (const ch of data) {
    if (ch === "\r" || ch === "\n") {
      const line = state.inputBuffer.trim();
      state.inputBuffer = "";
      state.outputTail = "";
      state.blockedUntilNextCommand = false;
      if (SUDO_COMMAND_RE.test(line)) {
        state.lastSudoCommandAt = now;
      }
      continue;
    }

    if (ch === "\u007f" || ch === "\b") {
      state.inputBuffer = state.inputBuffer.slice(0, -1);
      continue;
    }

    if (ch === "\u0003" || ch === "\u0015") {
      state.inputBuffer = "";
      state.blockedUntilNextCommand = false;
      continue;
    }

    if (ch >= " ") {
      state.inputBuffer = (state.inputBuffer + ch).slice(-256);
    }
  }
}

export function shouldAutofillSudoPrompt(state, chunk, { password, now = Date.now() } = {}) {
  if (!state || !password) {
    return false;
  }

  const cleanChunk = stripAnsi(chunk);
  state.outputTail = (state.outputTail + cleanChunk).slice(-320);

  if (SUDO_FAILURE_RE.test(cleanChunk)) {
    state.blockedUntilNextCommand = true;
    return false;
  }

  if (state.blockedUntilNextCommand) {
    return false;
  }

  if (state.lastAutofillAt > 0 && now - state.lastAutofillAt < AUTOFILL_COOLDOWN_MS) {
    return false;
  }

  const recentSudoCommand =
    state.lastSudoCommandAt > 0 && now - state.lastSudoCommandAt <= SUDO_COMMAND_WINDOW_MS;
  const isExplicitSudoPrompt = EXPLICIT_SUDO_PROMPT_RE.test(state.outputTail);
  const isGenericAfterSudo =
    recentSudoCommand && GENERIC_PASSWORD_PROMPT_RE.test(state.outputTail);

  if (!isExplicitSudoPrompt && !isGenericAfterSudo) {
    return false;
  }

  state.lastAutofillAt = now;
  state.outputTail = "";
  return true;
}
