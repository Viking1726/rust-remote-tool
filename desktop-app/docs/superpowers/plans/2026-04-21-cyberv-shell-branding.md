# CyberV Shell Branding Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the current soft/glowy app icon with the approved sharp `Hard Split V` icon, regenerate macOS icon assets, rebuild the unsigned `.app`, and reinstall the app cleanly as `CyberV Shell`.

**Architecture:** Keep the already-approved naming and bundle metadata as-is, and limit implementation to the icon source, generated icon assets, bundle output, and reinstall flow. Use the SVG source in `src-tauri/icons/` as the single source of truth, generate derived icons with the Tauri CLI, then rebuild and reinstall the macOS app bundle to avoid stale executables or icon files.

**Tech Stack:** Tauri 2 CLI, Rust/Tauri desktop app, SVG source icon, macOS `.app` bundling, Node test runner

---

### Task 1: Replace The Source Icon With The Final Hard Split V

**Files:**
- Modify: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/icons/cyberv-shell.svg`
- Test: `/Users/viking/rust-remote-tool/desktop-app/web/app-branding.test.js`

- [ ] **Step 1: Keep the branding regression test in place**

```js
test("uses CyberV Shell as the mac app brand", () => {
  assert.equal(packageJson.name, "cyberv-shell");
  assert.equal(tauriConfig.productName, "CyberV Shell");
  assert.equal(tauriConfig.mainBinaryName, "CyberV Shell");
  assert.equal(tauriConfig.identifier, "com.viking.cybervshell");
  assert.equal(tauriConfig.app.windows[0].title, "CyberV Shell");
  assert.equal(tauriConfig.bundle.active, true);
  assert.deepEqual(tauriConfig.bundle.icon, ["icons/icon.icns", "icons/icon.png"]);
});
```

- [ ] **Step 2: Run the branding test before changing the icon**

Run: `node --test web/app-branding.test.js`  
Expected: PASS, confirming metadata is already stable before icon refinement.

- [ ] **Step 3: Replace the current SVG with the approved sharp mark**

Use a minimal, high-contrast SVG with:

```svg
<svg width="1024" height="1024" viewBox="0 0 1024 1024" fill="none" xmlns="http://www.w3.org/2000/svg">
  <rect width="1024" height="1024" rx="248" fill="url(#bg)"/>
  <path d="M314 236L490 658" stroke="url(#accent)" stroke-width="104" stroke-linecap="round"/>
  <path d="M710 236L534 658" stroke="url(#accent)" stroke-width="104" stroke-linecap="round"/>
  <circle cx="512" cy="718" r="42" fill="#DFFF96"/>
</svg>
```

Constraints:

- no blur filter
- no glow filter
- no hairline detail that depends on retina scale
- one bottom anchor node only

- [ ] **Step 4: Save the SVG and do a quick static sanity check**

Run: `file src-tauri/icons/cyberv-shell.svg`  
Expected: reports SVG/XML text, no parse errors.

### Task 2: Regenerate Icon Assets From The New SVG

**Files:**
- Modify: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/icons/icon.icns`
- Modify: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/icons/icon.png`
- Modify: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/icons/32x32.png`
- Modify: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/icons/64x64.png`
- Modify: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/icons/128x128.png`
- Modify: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/icons/128x128@2x.png`

- [ ] **Step 1: Regenerate the icon set from the SVG**

Run:

```bash
./node_modules/.bin/tauri icon src-tauri/icons/cyberv-shell.svg -o src-tauri/icons
```

Expected: CLI prints generated files including `icon.icns`, `icon.png`, and the PNG sizes.

- [ ] **Step 2: Verify the generated icon files exist**

Run:

```bash
ls -lh src-tauri/icons | sed -n '1,40p'
```

Expected: includes `icon.icns`, `icon.png`, `32x32.png`, `64x64.png`, `128x128.png`, `128x128@2x.png`.

- [ ] **Step 3: Re-run the branding regression test**

Run: `node --test web/app-branding.test.js`  
Expected: PASS, confirming the icon generation did not disturb bundle config.

### Task 3: Rebuild, Bundle, Reinstall, And Verify The macOS App

**Files:**
- Modify: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/target/release/bundle/macos/CyberV Shell.app`
- Modify: `/Applications/CyberV Shell.app`
- Test: `/Users/viking/rust-remote-tool/desktop-app/package.json`
- Test: `/Users/viking/rust-remote-tool/desktop-app/src-tauri/src/main.rs`

- [ ] **Step 1: Run the full JS test suite**

Run: `npm test`  
Expected: PASS, including `web/app-branding.test.js`.

- [ ] **Step 2: Run the Rust test suite**

Run:

```bash
PATH=/Users/viking/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH \
/Users/viking/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo test
```

Expected: PASS with all Rust tests green.

- [ ] **Step 3: Build the debug binary once**

Run:

```bash
PATH=/Users/viking/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH \
/Users/viking/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo build
```

Expected: PASS.

- [ ] **Step 4: Build the unsigned macOS app bundle**

Run:

```bash
env PATH=/Users/viking/.rustup/toolchains/stable-aarch64-apple-darwin/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin \
./node_modules/.bin/tauri build --bundles app --no-sign
```

Expected:

- build succeeds
- bundle lands at `/Users/viking/rust-remote-tool/desktop-app/src-tauri/target/release/bundle/macos/CyberV Shell.app`

- [ ] **Step 5: Cleanly replace the installed app**

Run:

```bash
pkill -x "CyberV Shell" || true
rm -rf "/Applications/CyberV Shell.app"
ditto "/Users/viking/rust-remote-tool/desktop-app/src-tauri/target/release/bundle/macos/CyberV Shell.app" "/Applications/CyberV Shell.app"
```

Expected: installed app is replaced with no stale executable left behind.

- [ ] **Step 6: Verify the installed bundle metadata**

Run:

```bash
plutil -p "/Applications/CyberV Shell.app/Contents/Info.plist" | rg "CFBundleDisplayName|CFBundleExecutable|CFBundleName|CFBundleIdentifier"
```

Expected:

- `CFBundleDisplayName` => `CyberV Shell`
- `CFBundleExecutable` => `CyberV Shell`
- `CFBundleIdentifier` => `com.viking.cybervshell`
- `CFBundleName` => `CyberV Shell`

- [ ] **Step 7: Launch the installed app**

Run:

```bash
open -a "/Applications/CyberV Shell.app"
```

Expected: the installed app opens from `/Applications`.

- [ ] **Step 8: Verify the running process path**

Run:

```bash
ps -axo pid,ppid,command | grep -F "/Applications/CyberV Shell.app/Contents/MacOS/CyberV Shell" | grep -v grep
```

Expected: one running process with the installed app executable path.

## Self-Review

- Spec coverage: name, identifier, icon direction, app bundle output, reinstall flow, and verification are all covered.
- Placeholder scan: no TODO/TBD text remains.
- Type consistency: all naming references use `CyberV Shell`, `cyberv-shell`, and `com.viking.cybervshell` consistently.

## Notes

- The current workspace is not inside a git repository, so commit steps are intentionally omitted.
