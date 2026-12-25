import assert from "node:assert/strict";
import test from "node:test";

import {
  extractPlaintextSecrets,
  hostUsesKeychainSecrets,
  mergeHostWithSecrets,
  stripHostSecrets,
} from "./host-secrets.js";

test("extractPlaintextSecrets migrates plaintext secrets and preserves host metadata", () => {
  const hosts = [
    {
      id: "host-1",
      name: "测试环境-36",
      command: "ssh user@172.17.80.36",
      password: "secret-password",
      passphrase: "",
      jumpCommand: "ssh dev@10.144.20.18 -p 22022",
      jumpPassword: "jump-password",
      jumpPassphrase: "",
    },
    {
      id: "host-2",
      name: "Agent Only",
      command: "ssh root@10.0.0.1",
      password: "",
      passphrase: "",
      jumpCommand: "",
      jumpPassword: "",
      jumpPassphrase: "",
    },
  ];

  const { hasPlaintext, secretsToMigrate, sanitizedHosts } = extractPlaintextSecrets(hosts);
  assert.equal(hasPlaintext, true);
  assert.deepEqual(secretsToMigrate, {
    "host-1": {
      password: "secret-password",
      passphrase: "",
      sudoPassword: "",
      jumpPassword: "jump-password",
      jumpPassphrase: "",
    },
  });
  assert.deepEqual(sanitizedHosts[0], {
    id: "host-1",
    name: "测试环境-36",
    command: "ssh user@172.17.80.36",
    jumpCommand: "ssh dev@10.144.20.18 -p 22022",
    hasPassword: true,
    hasPassphrase: false,
    hasSudoPassword: false,
    hasJumpPassword: true,
    hasJumpPassphrase: false,
  });
  assert.equal("password" in sanitizedHosts[0], false);
  assert.equal(hostUsesKeychainSecrets(sanitizedHosts[0]), true);
  assert.equal(hostUsesKeychainSecrets(sanitizedHosts[1]), false);
});

test("mergeHostWithSecrets restores credentials from unlocked keychain map", () => {
  const sanitized = stripHostSecrets(
    {
      id: "host-1",
      name: "Prod",
      command: "ssh root@10.0.0.8",
      jumpCommand: "",
    },
    { password: "p1", passphrase: "", jumpPassword: "", jumpPassphrase: "" },
  );

  const merged = mergeHostWithSecrets(sanitized, { password: "p1" });
  assert.equal(merged.password, "p1");
  assert.equal(merged.passphrase, "");
});
