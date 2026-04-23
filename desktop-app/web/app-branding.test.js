import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const tauriConfig = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url)));
const packageJson = JSON.parse(readFileSync(new URL("../package.json", import.meta.url)));

test("uses CyberV Shell as the mac app brand", () => {
  assert.equal(packageJson.name, "cyberv-shell");
  assert.equal(tauriConfig.productName, "CyberV Shell");
  assert.equal(tauriConfig.mainBinaryName, "CyberV Shell");
  assert.equal(tauriConfig.identifier, "com.viking.cybervshell");
  assert.equal(tauriConfig.app.windows[0].title, "CyberV Shell");
  assert.equal(tauriConfig.bundle.active, true);
  assert.deepEqual(tauriConfig.bundle.icon, ["icons/icon.icns", "icons/icon.png"]);
});
