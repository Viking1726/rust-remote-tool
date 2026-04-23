import test from "node:test";
import assert from "node:assert/strict";

import {
  activateSession,
  appendSessionOutput,
  createSessionRecord,
  findReusableSession,
  updateSession,
} from "./session-registry.js";

test("createSessionRecord builds a disconnected session shell placeholder", () => {
  const session = createSessionRecord({
    id: "session-1",
    hostId: "host-prod",
    title: "Production",
    command: "ssh root@10.0.0.8 -p 22022",
  });

  assert.deepEqual(session, {
    id: "session-1",
    hostId: "host-prod",
    title: "Production",
    command: "ssh root@10.0.0.8 -p 22022",
    shellId: null,
    connected: false,
    active: false,
    output: "",
  });
});

test("activateSession marks only the requested session as active", () => {
  const sessions = [
    createSessionRecord({ id: "a", hostId: "1", title: "A", command: "ssh a" }),
    createSessionRecord({ id: "b", hostId: "2", title: "B", command: "ssh b" }),
  ];

  assert.deepEqual(
    activateSession(sessions, "b").map((session) => ({ id: session.id, active: session.active })),
    [
      { id: "a", active: false },
      { id: "b", active: true },
    ],
  );
});

test("appendSessionOutput accumulates terminal transcript for later session switching", () => {
  const sessions = [createSessionRecord({ id: "a", hostId: "1", title: "A", command: "ssh a" })];

  assert.equal(appendSessionOutput(sessions, "a", "pwd\r\n")[0].output, "pwd\r\n");
});

test("findReusableSession prefers connected host match before command match", () => {
  const sessions = [
    { ...createSessionRecord({ id: "a", hostId: "host-prod", title: "A", command: "ssh one" }), connected: true },
    { ...createSessionRecord({ id: "b", hostId: null, title: "B", command: "ssh root@10.0.0.8" }), connected: true },
  ];

  assert.equal(
    findReusableSession(sessions, {
      hostId: "host-prod",
      command: "ssh root@10.0.0.8",
    })?.id,
    "a",
  );
});

test("updateSession patches the matching session only", () => {
  const sessions = [
    createSessionRecord({ id: "a", hostId: "1", title: "A", command: "ssh a" }),
    createSessionRecord({ id: "b", hostId: "2", title: "B", command: "ssh b" }),
  ];

  assert.deepEqual(
    updateSession(sessions, "b", { connected: true, shellId: 42 }).map((session) => ({
      id: session.id,
      connected: session.connected,
      shellId: session.shellId,
    })),
    [
      { id: "a", connected: false, shellId: null },
      { id: "b", connected: true, shellId: 42 },
    ],
  );
});
