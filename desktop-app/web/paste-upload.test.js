import assert from "node:assert/strict";
import test from "node:test";

import { resolvePasteAction, shouldInterceptTerminalPaste } from "./paste-upload.js";

test("prefers native clipboard file paths over browser blobs and filename text", () => {
  const action = resolvePasteAction({
    nativePaths: ["/Users/viking/Desktop/release.tar.gz"],
    browserFiles: [{ name: "icon.png", size: 1200 }],
    text: "release.tar.gz",
  });

  assert.deepEqual(action, {
    type: "upload-paths",
    paths: ["/Users/viking/Desktop/release.tar.gz"],
  });
});

test("falls back to browser blobs when clipboard has an in-memory image", () => {
  const file = { name: "screenshot.png", size: 2048 };
  const action = resolvePasteAction({
    nativePaths: [],
    browserFiles: [file],
    text: "",
  });

  assert.deepEqual(action, {
    type: "upload-blobs",
    files: [file],
  });
});

test("falls back to normal text paste when clipboard contains plain text", () => {
  const action = resolvePasteAction({
    nativePaths: [],
    browserFiles: [],
    text: "ls -la /tmp",
  });

  assert.deepEqual(action, {
    type: "paste-text",
    text: "ls -la /tmp",
  });
});

test("does not intercept paste when hosts or palette overlay is open", () => {
  assert.equal(
    shouldInterceptTerminalPaste({
      hostsOverlayHidden: false,
      paletteOverlayHidden: true,
      target: null,
    }),
    false,
  );
  assert.equal(
    shouldInterceptTerminalPaste({
      hostsOverlayHidden: true,
      paletteOverlayHidden: false,
      target: null,
    }),
    false,
  );
});

test("intercepts xterm helper textarea inside terminal but ignores other inputs", () => {
  const xtermTextarea = {
    tagName: "TEXTAREA",
    closest(selector) {
      return selector === "#terminal" ? {} : null;
    },
  };
  const externalInput = {
    tagName: "INPUT",
    closest() {
      return null;
    },
  };

  assert.equal(
    shouldInterceptTerminalPaste({
      hostsOverlayHidden: true,
      paletteOverlayHidden: true,
      target: xtermTextarea,
    }),
    true,
  );
  assert.equal(
    shouldInterceptTerminalPaste({
      hostsOverlayHidden: true,
      paletteOverlayHidden: true,
      target: externalInput,
    }),
    false,
  );
});
