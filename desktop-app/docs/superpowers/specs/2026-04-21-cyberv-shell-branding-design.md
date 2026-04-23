# CyberV Shell Branding Design

## Scope

This design covers the final branding pass for the macOS desktop app:

- official app name
- bundle identifier
- macOS app icon direction
- app bundle output and install target

This does not change terminal behavior, SSH behavior, or session management.

## Approved Decisions

### Name

- Official product name: `CyberV Shell`
- Internal npm package name: `cyberv-shell`
- Rust crate name: `cyberv-shell`
- macOS bundle identifier: `com.viking.cybervshell`

### Icon Direction

- Final direction: `A. Hard Split V`
- Rationale:
  - clearer than the previous glowing icon
  - better recognition in small Dock/App Switcher sizes
  - still keeps the CyberV brand signal through the split `V`
  - avoids literal terminal-window metaphors

## Visual Design

### Symbol

The icon symbol is a hard-edged split `V` with a small anchor node at the bottom:

- thick, high-contrast `V` strokes
- no soft glow
- no blur-dependent details
- one small bottom node as a recognition anchor

### Surface

- dark graphite tile background
- subtle depth only from the tile itself
- no internal chrome-like decoration
- green/cyan accent gradient reserved for the symbol only

### Priority

The design optimizes for:

1. recognizability at small sizes
2. consistency with the existing dark green terminal theme
3. cleaner brand presence in Dock, Finder, and Cmd+Tab

## Implementation Plan

### Assets

- replace the current source icon with the final `Hard Split V` SVG
- regenerate app icons using Tauri icon generation
- ensure `icon.icns` is used by the macOS bundle

### App Metadata

Update all user-visible branding surfaces to `CyberV Shell`:

- `tauri.conf.json`
- web document title
- runtime app title usage
- package metadata
- Rust package metadata where appropriate

### macOS Bundle

- keep macOS bundle generation enabled
- produce a local unsigned `.app` bundle
- install bundle to `/Applications/CyberV Shell.app`
- ensure the bundle contains only the final executable and icon assets

## Error Handling

- if Tauri icon generation fails, stop and fix the SVG source rather than hand-editing generated icons
- if bundle install leaves stale files, remove the old `.app` fully before reinstalling
- if macOS still shows an old process/app name, verify `Info.plist` and the executable path inside the bundle

## Verification

The branding work is complete only if all of the following are true:

- JS branding test passes
- existing JS session/command tests still pass
- Rust tests still pass
- app builds successfully
- `tauri build --bundles app --no-sign` succeeds
- resulting bundle shows:
  - `CyberV Shell` as bundle name
  - `com.viking.cybervshell` as identifier
  - final icon in `Contents/Resources/icon.icns`
- installed app launches from `/Applications/CyberV Shell.app`

## Out of Scope

- notarization
- signing
- DMG packaging
- Windows/Linux branding parity
- saved host storage key migration

## Notes

- The project directory is not currently inside a git repository, so this design document cannot be committed from the current workspace state.
