import { parseJumpInput, parseSshShortcut } from "./ssh-command.js";

export function buildPaletteItems({ query, savedHosts, sessions }) {
  const trimmedQuery = String(query || "").trim();
  const normalized = normalize(query);
  const hostsById = new Map((savedHosts || []).map((host) => [host.id, host]));
  const parsedQuickSsh = trimmedQuery ? parseSshShortcut(trimmedQuery) : null;
  const hasExactSavedHost = Boolean(
    parsedQuickSsh &&
      (savedHosts || []).some((host) => String(host.command || "").trim() === trimmedQuery),
  );

  const createItems =
    parsedQuickSsh && !hasExactSavedHost
      ? [
          {
            type: "create",
            id: "create-ssh",
            title: `Connect & Save: ${parsedQuickSsh.user}@${parsedQuickSsh.host}`,
            subtitle: trimmedQuery,
            jumpDetail: formatJumpDetail(parsedQuickSsh.jump),
            command: trimmedQuery,
            defaultName: `${parsedQuickSsh.user}@${parsedQuickSsh.host}`,
          },
        ]
      : [];

  const sessionItems = (sessions || [])
    .map((session) => {
      const linkedHost = session.hostId ? hostsById.get(session.hostId) : null;
      const jumpDetail = formatJumpDetail(resolveSessionJump(session, linkedHost));
      return {
        type: "session",
        id: session.id,
        title: session.title,
        subtitle: session.command,
        jumpDetail,
        connected: !!session.connected,
        active: !!session.active,
        hostId: session.hostId || null,
        command: session.command,
      };
    })
    .filter(
      (item) =>
        matchesQuery(item.title, normalized) ||
        matchesQuery(item.subtitle, normalized) ||
        matchesQuery(item.jumpDetail, normalized),
    );

  const hostItems = (savedHosts || [])
    .map((host) => {
      const jumpDetail = formatJumpDetail(resolveHostJump(host));
      return {
        type: "host",
        id: host.id,
        title: host.name,
        subtitle: host.command,
        jumpDetail,
        hostId: host.id,
        command: host.command,
      };
    })
    .filter(
      (item) =>
        matchesQuery(item.title, normalized) ||
        matchesQuery(item.subtitle, normalized) ||
        matchesQuery(item.jumpDetail, normalized),
    );

  return [...createItems, ...sessionItems, ...hostItems];
}

function resolveSessionJump(session, linkedHost) {
  if (session?.config?.jump) {
    return session.config.jump;
  }

  const parsed = parseSshShortcut(session?.command || "");
  if (parsed?.jump) {
    return parsed.jump;
  }

  return linkedHost ? resolveHostJump(linkedHost) : null;
}

function resolveHostJump(host) {
  const explicitJump = parseJumpInput(host?.jumpCommand || "");
  if (explicitJump) {
    return explicitJump;
  }

  const parsed = parseSshShortcut(host?.command || "");
  return parsed?.jump || null;
}

function formatJumpDetail(jump) {
  if (!jump?.host || !jump?.user) {
    return "";
  }

  const port = jump.port ?? 22;
  const keyPart = jump.key ? ` · key ${jump.key}` : "";
  return `via ${jump.user}@${jump.host}:${port}${keyPart}`;
}

export function resolvePaletteAction({ item, sessions }) {
  if (!item) {
    return null;
  }

  if (item.type === "create") {
    return {
      type: "create",
      command: item.command,
      defaultName: item.defaultName,
    };
  }

  if (item.type === "session") {
    return {
      type: "switch",
      sessionId: item.id,
    };
  }

  const reusable = (sessions || []).find(
    (session) =>
      session.connected &&
      ((item.hostId && session.hostId === item.hostId) || session.command === item.command),
  );

  if (reusable) {
    return {
      type: "switch",
      sessionId: reusable.id,
    };
  }

  return {
    type: "connect",
    hostId: item.hostId,
    command: item.command,
  };
}

function normalize(value) {
  return String(value || "").trim().toLowerCase();
}

function matchesQuery(value, normalizedQuery) {
  if (!normalizedQuery) {
    return true;
  }

  return normalize(value).includes(normalizedQuery);
}
