export const MAX_SESSION_OUTPUT_LENGTH = 200_000;

export function createSessionRecord({ id, hostId = null, title, command }) {
  return {
    id,
    hostId,
    title,
    command,
    shellId: null,
    connected: false,
    active: false,
    output: "",
  };
}

export function activateSession(sessions, sessionId) {
  return sessions.map((session) => ({
    ...session,
    active: session.id === sessionId,
  }));
}

export function appendSessionOutput(sessions, sessionId, chunk) {
  return sessions.map((session) =>
    session.id === sessionId
      ? {
          ...session,
          output: `${session.output}${chunk}`.slice(-MAX_SESSION_OUTPUT_LENGTH),
        }
      : session,
  );
}

export function findReusableSession(sessions, { hostId = null, command }) {
  return (
    sessions.find((session) => session.connected && hostId && session.hostId === hostId) ||
    sessions.find((session) => session.connected && session.command === command) ||
    null
  );
}

export function updateSession(sessions, sessionId, patch) {
  return sessions.map((session) =>
    session.id === sessionId
      ? {
          ...session,
          ...patch,
        }
      : session,
  );
}
