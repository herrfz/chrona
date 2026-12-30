# Chrona

Chrona is a cross-platform desktop photo library for organizing, browsing, and importing photos and videos. It indexes media from folders on your computer, keeps the originals in place, and provides a fast chronological gallery with no cloud upload required.

Built with Tauri 2, Rust, React, TypeScript, SQLite, and TanStack Virtual.

## Features

- Browse photos and videos in All Photos, Months, and Years views.
- Gallery assets are ordered oldest first by default, with unknown dates shown last.
- Virtualized, responsive gallery with adjustable thumbnail size and remembered size, scroll position, and window size between launches.
- Full-resolution image viewing, zoom and pan, keyboard navigation, and native video playback.
- Live Photo pairing with hover/click playback.
- Capture-date metadata from EXIF, video metadata, filenames, and filesystem timestamps.
- Persistent thumbnail cache and SQLite asset index.
- Import media without modifying originals:
  - Preview photos, videos, Live Photos, duplicates, uncertain dates, and conflicts.
  - Organize files by configurable date-based folder templates.
  - Skip or uniquely name exact duplicates.
  - Use filesystem dates or an `Unknown` folder for missing capture dates.
  - Copy Live Photo groups together and verify copied files.
- Manage multiple library folders and import destinations.
- Scan for new, changed, moved, or missing files.
- Keep offline assets and thumbnails indexed while their source is disconnected.
- Reconnect or relocate sources when an external drive or folder moves.
- Reveal originals in the operating system file manager.
- Create native macOS, Windows, and Linux application bundles.

Chrona is local-first. It does not upload media or require an account.

## Installation

### Download a packaged build

Build artifacts from CI are attached to GitHub Actions workflow runs. Choose the package for your operating system:

- macOS: `.dmg` for Apple Silicon or Intel
- Windows: `.msi`
- Linux: `.deb`

These packages are unsigned. Depending on your platform, your browser or operating system may show a warning:

- macOS: approve the app in **System Settings > Privacy & Security** if Gatekeeper blocks the first launch.
- Windows: select **More info > Run anyway** if SmartScreen blocks the first launch.
- Linux: install the `.deb` package with your package manager or `apt`.

Chrona stores its SQLite database and thumbnail cache in the operating system's app-data directory for `com.chrona.desktop`.

### Build and install locally

Install the prerequisites in [System requirements](#system-requirements), then run:

```bash
npm ci
npm run tauri -- build
```

The native packages are written under `src-tauri/target/release/bundle`.

## Using Chrona

### Add a library source

A source is an existing folder whose photos and videos should appear in the library. Adding a source does not move or modify its files.

1. Open **Settings** from the sidebar.
2. Select **Add source folder**.
3. Choose a folder in the native folder picker.
4. Chrona adds the source and scans it for supported media.

To rescan a source, use the **Scan** button beside it in Settings. To move or reconnect an available or offline source, use the folder button beside it and select the new folder location.

### Remove a library source

In **Settings**, use the trash button beside a source to remove it. Removing a source removes its index entries and settings from Chrona; it does not delete media from the source folder.

If a source is offline or moved, Chrona keeps its assets and cached thumbnails indexed until the source is rescanned or removed. Availability is checked at startup and during refresh and scans; Chrona does not continuously monitor mount changes.

### Add an import destination

An import destination is a folder to which Chrona copies selected originals.

1. Open **Settings**.
2. Select **Add import destination**.
3. Choose a folder.
4. Set the folder template and duplicate/missing-date policies as needed.

Available folder-template placeholders are:

- `{YYYY}`
- `{MM}`
- `{DD}`
- `{YYYY-MM}`
- `{YYYY-MM-DD}`
- `{YYYY_MM}`
- `{YYYY_MM_DD}`

For example, `{YYYY}/{MM}/{DD}` creates folders such as `2026/12/30`.

### Import media

1. Open **Import**.
2. Select an import source folder.
3. Select an import destination.
4. Select **Create preview** to inspect target paths, duplicates, conflicts, capture dates, size, and available disk space.
5. Adjust the selected items if needed, then select **Import**.

Chrona copies originals, verifies their hashes, preserves timestamps where supported, and does not change or overwrite files on name conflicts. If a destination is already configured as a library source, it is rescanned after a successful import.

Use the trash button beside a destination in Settings to remove its configuration. Removing a destination does not delete files from that folder.

### Supported media

The app scans and indexes common image and video files recognized by the Rust scanner and media decoders. Native WebView playback is determined by the codecs available in your operating system.

AppleDouble resource-fork sidecars named `._*` are ignored.

## Optional FFmpeg support

FFmpeg and FFprobe can improve thumbnail and metadata support for HEIC and video files:

- `ffmpeg` generates fallback thumbnails.
- `ffprobe` reads video duration and creation metadata.

Install both executables and add them to `PATH`. They are not bundled with Chrona. Without FFprobe, the importer falls back to filename, source-path, and filesystem dates.

## Development

### System requirements

- Node.js 22 or newer is used in CI. Node.js 20.19+ is also compatible with the current Vite setup.
- npm
- Rust 1.92 or newer
- Platform build dependencies required by Tauri 2:
  - macOS: Xcode Command Line Tools
  - Windows: Microsoft C++ Build Tools and WebView2
  - Linux: GTK 3, WebKitGTK 4.1, AppIndicator, librsvg, OpenSSL development files, and standard build tools

Ubuntu 22.04 dependencies:

```bash
sudo apt-get update
sudo apt-get install --yes \
  build-essential \
  curl \
  file \
  libayatana-appindicator3-dev \
  libgtk-3-dev \
  libssl-dev \
  libwebkit2gtk-4.1-dev \
  libxdo-dev \
  librsvg2-dev \
  patchelf
```

Windows MSI builds require the optional VBScript Windows feature. It is enabled on most Windows installations.

### Setup

```bash
git clone https://github.com/herrfz/chrona.git
cd chrona
npm ci
npm run tauri -- dev
```

The Tauri command starts the Vite development server and native desktop shell.

### Architecture

```mermaid
flowchart TD
    UI[React + TypeScript UI] -->|Tauri commands| CMD[Rust command handlers]
    UI <-->|Scan and import progress events| CMD
    CMD --> DB[SQLite database]
    CMD --> LIB[Library scanner]
    CMD --> IMP[Importer planner and executor]
    CMD --> MED[Thumbnail and media handling]
    LIB --> FS[(Source folders)]
    IMP --> FS
    MED --> CACHE[(Thumbnail cache)]
    LIB --> DB
    IMP --> DB
    MED --> DB
    DB --> DATA[(App-data directory\nchrona.db)]
    CACHE --> DATA
```

- The React frontend provides the gallery, media viewer, settings, and import workflow.
- Tauri commands bridge frontend actions to Rust services.
- The Rust library scanner discovers and reconciles media under configured source folders, processes changed files with a bounded worker pool, and commits indexed results in SQLite batches.
- The importer plans and copies files into configured destinations.
- SQLite stores source, destination, asset, Live Photo, and import metadata.
- Thumbnail files are cached separately from the SQLite index in the app-data directory.
- Native folder dialogs, file revealing, and platform WebView playback are handled through Tauri plugins and the operating system.

### Project layout

- `src/` — React and TypeScript application.
- `src/components/` — gallery, importer, media viewer, settings, sidebar, and toolbar UI.
- `src/hooks/` — React hooks.
- `src/services/` — frontend service code.
- `src/stores/` — frontend state.
- `src/types/` — shared frontend types.
- `src-tauri/src/` — Rust Tauri commands and application services.
- `src-tauri/src/database/` — SQLite schema and queries.
- `src-tauri/src/library/` — scanning and source availability.
- `src-tauri/src/importer/` — import planning and copying.
- `src-tauri/src/media/` — thumbnail and media handling.

## Scripts and checks

Frontend:

```bash
npm run dev       # Start the Vite development server
npm run build     # TypeScript and Vite production build
npm run lint      # Run Oxlint
npm run preview   # Preview the built frontend
```

Rust:

```bash
cargo test --manifest-path src-tauri/Cargo.toml -- --test-threads=1
cargo check --manifest-path src-tauri/Cargo.toml
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
```

Run all CI-equivalent frontend and Rust checks:

```bash
npm ci
npm run lint
npm run build
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo test --manifest-path src-tauri/Cargo.toml -- --test-threads=1
cargo check --manifest-path src-tauri/Cargo.toml
```

## Production packages

Build the native bundle for the current platform:

```bash
npm ci
npm run tauri -- build
```

Build a specific bundle type:

```bash
npm run tauri -- build --bundles deb
npm run tauri -- build --bundles dmg
npm run tauri -- build --bundles msi
```

CI builds Linux `.deb`, Apple Silicon and Intel macOS `.dmg`, and Windows `.msi` packages. Output is also uploaded as workflow artifacts.
