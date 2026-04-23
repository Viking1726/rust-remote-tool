import test from "node:test";
import assert from "node:assert/strict";

import { formatConnectFailure, shouldEchoLocalInterrupt } from "./session-state.js";

test("formats password authentication failures for saved hosts", () => {
  const message =
    "authenticate dev with password: [Session(-18)] Authentication failed (username/password)";

  assert.equal(
    formatConnectFailure({
      errorMessage: message,
      label: "跳板机",
      user: "dev",
      host: "10.144.20.18",
      port: 22,
    }),
    "connect failed: 跳板机 (dev@10.144.20.18) password rejected",
  );
});

test("formats generic failures without duplicating the target label", () => {
  assert.equal(
    formatConnectFailure({
      errorMessage: "connect to 127.0.0.1:22: Connection refused (os error 61)",
      label: "root@127.0.0.1",
      user: "root",
      host: "127.0.0.1",
      port: 22,
    }),
    "connect failed: root@127.0.0.1: connect to 127.0.0.1:22: Connection refused (os error 61)",
  );
});

test("does not echo control-c in idle mode when the local line is empty", () => {
  assert.equal(shouldEchoLocalInterrupt(""), false);
});

test("keeps normal control-c echo when the user already typed something", () => {
  assert.equal(shouldEchoLocalInterrupt("ssh root@10.0.0.8"), true);
});
