export function formatConnectFailure({ errorMessage, label, user, host, port }) {
  const message = String(errorMessage || "").trim() || "connection failed";
  const target = formatTargetLabel({ label, user, host, port });
  const authMethod = detectRejectedAuthMethod(message);

  if (authMethod) {
    return `connect failed: ${target} ${authMethod} rejected`;
  }

  return `connect failed: ${target}: ${message}`;
}

export function shouldEchoLocalInterrupt(localLine) {
  return String(localLine || "").length > 0;
}

function formatTargetLabel({ label, user, host, port }) {
  const base = `${user}@${host}`;
  const withPort = port && port !== 22 ? `${base}:${port}` : base;
  const trimmedLabel = String(label || "").trim();

  if (!trimmedLabel) {
    return withPort;
  }

  if (trimmedLabel === base || trimmedLabel === withPort) {
    return trimmedLabel;
  }

  return `${trimmedLabel} (${base})`;
}

function detectRejectedAuthMethod(message) {
  if (!/authentication failed/i.test(message)) {
    return null;
  }

  const match = message.match(/authenticate\s+\S+\s+with\s+(password|key(?:\s+\S+)?)/i);
  if (!match) {
    return "authentication";
  }

  if (match[1].toLowerCase().startsWith("key")) {
    return "key";
  }

  return "password";
}
