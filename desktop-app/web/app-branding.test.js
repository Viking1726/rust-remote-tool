import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const tauriConfig = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url)));

test("uses Vektor as the mac app brand while preserving storage identifier", () => {
  assert.equal(tauriConfig.productName, "Vektor");
  assert.equal(tauriConfig.mainBinaryName, "Vektor");
  assert.equal(tauriConfig.identifier, "com.viking.cybervshell");
  assert.equal(tauriConfig.app.windows[0].title, "Vektor");
  assert.equal(tauriConfig.bundle.active, true);
  assert.deepEqual(tauriConfig.bundle.icon, ["icons/icon.icns", "icons/icon.png"]);
});
