export function shouldInterceptTerminalPaste({
  hostsOverlayHidden,
  paletteOverlayHidden,
  target,
}) {
  if (!hostsOverlayHidden || !paletteOverlayHidden) {
    return false;
  }

  if (target && typeof target.closest === "function") {
    if (target.closest("#hosts-overlay") || target.closest("#palette-overlay")) {
      return false;
    }

    const tagName = typeof target.tagName === "string" ? target.tagName.toUpperCase() : "";
    const isEditable =
      tagName === "INPUT" ||
      tagName === "TEXTAREA" ||
      Boolean(target.isContentEditable);

    if (isEditable && !target.closest("#terminal")) {
      return false;
    }
  }

  return true;
}

export function resolvePasteAction({ nativePaths, browserFiles, text }) {
  const normalizedPaths = Array.isArray(nativePaths)
    ? nativePaths.filter((path) => typeof path === "string" && path.trim().length > 0)
    : [];
  if (normalizedPaths.length > 0) {
    return {
      type: "upload-paths",
      paths: normalizedPaths,
    };
  }

  const normalizedFiles = Array.isArray(browserFiles) ? browserFiles.filter(Boolean) : [];
  if (normalizedFiles.length > 0) {
    return {
      type: "upload-blobs",
      files: normalizedFiles,
    };
  }

  if (typeof text === "string" && text.length > 0) {
    return {
      type: "paste-text",
      text,
    };
  }

  return { type: "none" };
}
