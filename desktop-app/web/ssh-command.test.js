import test from "node:test";
import assert from "node:assert/strict";

import { parseJumpInput, parseSshShortcut } from "./ssh-command.js";

test("parses target port even when -p appears after destination", () => {
  assert.deepEqual(parseSshShortcut("ssh dev@10.144.20.18 -p 22022"), {
    host: "10.144.20.18",
    user: "dev",
    port: 22022,
    key: null,
    jump: null,
  });
});

test("parses jump port even when -p appears after destination", () => {
  assert.deepEqual(parseJumpInput("ssh dev@10.144.20.18 -p 22022"), {
    host: "10.144.20.18",
    user: "dev",
    port: 22022,
    key: null,
    jump: null,
  });
});

test("still parses standard option-first ssh syntax", () => {
  assert.deepEqual(parseSshShortcut("ssh -p 22022 dev@10.144.20.18"), {
    host: "10.144.20.18",
    user: "dev",
    port: 22022,
    key: null,
    jump: null,
  });
});
