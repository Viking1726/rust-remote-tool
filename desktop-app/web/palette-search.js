export function buildPaletteItems({ query, savedHosts, sessions }) {
  const normalized = normalize(query);
  const sessionItems = (sessions || [])
    .filter((session) => matchesQuery(session.title, normalized) || matchesQuery(session.command, normalized))
    .map((session) => ({
      type: "session",
      id: session.id,
      title: session.title,
      subtitle: session.command,
      connected: !!session.connected,
      active: !!session.active,
      hostId: session.hostId || null,
      command: session.command,
    }));

  const hostItems = (savedHosts || [])
    .filter((host) => matchesQuery(host.name, normalized) || matchesQuery(host.command, normalized))
    .map((host) => ({
      type: "host",
      id: host.id,
      title: host.name,
      subtitle: host.command,
      hostId: host.id,
      command: host.command,
    }));

  return [...sessionItems, ...hostItems];
}

export function resolvePaletteAction({ item, sessions }) {
  if (!item) {
    return null;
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
