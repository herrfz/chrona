# React + TypeScript + Vite

This template provides a minimal setup to get React working in Vite with HMR and some Oxlint rules.

Currently, two official plugins are available:

- [@vitejs/plugin-react](https://github.com/vitejs/vite-plugin-react/blob/main/packages/plugin-react) uses [Oxc](https://oxc.rs)
- [@vitejs/plugin-react-swc](https://github.com/vitejs/vite-plugin-react/blob/main/packages/plugin-react-swc) uses [SWC](https://swc.rs/)

## React Compiler

The React Compiler is not enabled on this template because of its impact on dev & build performances. To add it, see [this documentation](https://react.dev/learn/react-compiler/installation).

## Expanding the Oxlint configuration

If you are developing a production application, we recommend enabling type-aware lint rules by installing `tsrs` and editing `.oxlintrc.json`:

```json
{
  "$schema": "./node_modules/oxlint/configuration_schema.json",
  "plugins": ["react", "typescript", "oxc"],
  "options": {
    "typeAware": true
  },
  "rules": {
    "react/rules-of-hooks": "error",
    "react/only-export-components": ["warn", { "allowConstantExport": true }]
  }
}
```

See the [Oxlint rules documentation](https://oxc.rs/docs/guide/usage/linter/rules) for the full list of rules and categories.
# Chrona

Chrona is a cross-platform, filesystem-based photo library and importer built with Tauri 2, Rust, React, TypeScript, and SQLite.

## Phase 1 features

- Persistent SQLite asset and source index
- Native folder selection
- Recursive source scanning
- EXIF capture-date extraction with filesystem timestamp fallback
- Offline/available source status
- Chronological gallery with All, Months, and Years grouping
- Adjustable thumbnail grid
- Individual media viewer with keyboard navigation
- Source management and manual rescans

## Development

Prerequisites:

- Node.js 20.19+ (22.12+ recommended)
- Rust 1.92+
- Platform build dependencies required by Tauri

```bash
npm install
npm run tauri -- dev
```

## Production build

```bash
npm run build
npm run tauri -- build
```

## Platform notes

- macOS: Xcode Command Line Tools are required.
- Windows: Microsoft C++ Build Tools and WebView2 are required.
- Linux: install GTK3, WebKitGTK 4.1, Ayatana AppIndicator, librsvg, and the standard build tools for your distribution. On Ubuntu:

  ```bash
  sudo apt-get install build-essential curl file libayatana-appindicator3-dev \
    libgtk-3-dev libssl-dev libwebkit2gtk-4.1-dev libxdo-dev librsvg2-dev patchelf
  ```

- Windows MSI builds require the optional VBScript Windows feature; it is enabled on most Windows installations.

FFmpeg and FFprobe are optional runtime dependencies for HEIC/video thumbnails, video duration, and video creation dates. They are not bundled; install them and make them available on `PATH` for the fallback decoders. Native WebView video playback depends on the codecs installed on each operating system.
The importer copies original files without decoding or re-encoding them. Without FFprobe, the planner falls back to filename, folder, and filesystem dates.

## Phase 2 features

- Persistent thumbnail cache with cache references in SQLite
- Image thumbnails generated with the Rust image decoder
- HEIC and video thumbnail fallback through FFmpeg when available
- FFprobe video duration extraction
- EXIF, filename, and filesystem date fallback metadata
- Incremental indexing based on file size and modification timestamp
- Scan progress events and cancellation
- Bounded, sequential thumbnail generation during scans

## Phase 3 features

- Windowed, virtualized gallery rendering with TanStack Virtual
- Responsive square thumbnail grids
- Adjustable thumbnail size
- All-Photos date overlay based on the first visible date row
- Month grouping by capture year and month
- Year overview with representative thumbnails
- Year-to-month navigation
- Paginated asset loading from SQLite
- Scroll position restoration when closing the media viewer

## Phase 4 features

- Full-resolution image and native video playback viewer
- Fit-to-window and actual-size modes
- Mouse-wheel and control-based zoom
- Pointer-drag panning when zoomed
- Previous/next navigation and keyboard arrows
- Escape-to-close and browser full-screen support
- Metadata information panel
- Reveal-original-file action through the operating system
- Adjacent image prefetching
- Offline cached-preview fallback in the viewer
- Video duration overlays in the gallery

## Phase 5 features

- Live Photo detection by exact base filename within the same directory
- Ambiguous stem matches are excluded
- Live Photo still and video stored as one logical gallery asset
- Associated video removed from standalone gallery items
- Live badge and LIVE label on paired stills
- Hover playback and click-to-pin playback
- Muted gallery and viewer Live Photo video playback
- Simultaneous decoding limited to the one currently active Live Photo
- Existing indexed sources are re-paired automatically at application startup
- Pairing requires exactly one still and one video with the same base name in the same folder

## Phase 6 features

- Persistent named import destinations and configurable `{YYYY}`, `{MM}`, `{DD}`, `{YYYY-MM}`, `{YYYY-MM-DD}`, `{YYYY_MM}`, and `{YYYY_MM_DD}` folder templates
- Native folder selection for import source and destinations
- Preview of discovered photos, videos, Live Photos, duplicates, uncertain dates, conflicts, target paths, total copy size, and available destination space
- Capture date priority: EXIF, video creation metadata (FFprobe), filename, source path, filesystem creation time, then modification time
- macOS AppleDouble resource-fork sidecars (`._*`) are excluded from imports and library scans, including cleanup of previously indexed sidecars
- Filename conflict suffixing and BLAKE3 duplicate detection
- Original-file copies through temporary files with hash verification, timestamp preservation, and no-clobber persistence; filesystems that do not support atomic no-replace rename use an exclusive-create copy fallback
- Live Photo groups copied together with coordinated destination naming
- Selective import, progress, cancellation, safe retries, and result summary
- Configurable exact-duplicate policy (skip or import with a unique name) and missing-date policy (filesystem date or Unknown folder)
- Configured library destinations are rescanned after a successful import

## Phase 7 features

- Best-effort filesystem volume identity is stored with each source (Unix device ID and Windows volume serial when available)
- Source status distinguishes available, offline, inaccessible, and partially scanned locations
- Offline and missing assets remain indexed, retain cached thumbnails, and are shown with availability labels
- Original-file actions and playback are disabled when the source or individual file is unavailable
- Sources that return at their previous location are detected and rescanned; users can reconnect or relocate a source through the native folder picker when its mount point changes
- Reconnection preserves the source ID and cached thumbnails, and requires the selected folder to contain at least one known indexed file when the source already has assets
- A complete scan reconciles missing files; canceled or incomplete scans retain existing entries and never mark unseen assets as missing
- Corrupt and unsupported media are retained with an explicit status rather than aborting the scan

Volume identity is best-effort and is not uniformly available on all filesystems. When the mount path changes or a volume cannot be identified, reconnect the source manually in Settings. Availability is checked on startup, refresh and scan; Chrona does not continuously monitor mount events.

## Phase 8 features

- Indexed chronological gallery ordering and deterministic pagination
- Direct asset lookup for thumbnail requests instead of loading the entire library
- Scans release the database lock while traversing files and processing media, so gallery queries remain responsive
- Concurrent scans are prevented, and source relocation/removal waits until a scan finishes
- Pagination prevents duplicate concurrent page requests
- The release bundle uses a unique application identifier and migrates an existing `com.tauri.dev` database and thumbnail cache without overwriting a newer database
- CI runs frontend lint/build and Rust formatting, tests, and checks
- CI creates native Linux `.deb`, macOS `.dmg`, and Windows `.msi` artifacts

## Packaging

The CI workflow runs on pushes, pull requests, and manual dispatches. Downloadable build artifacts are attached to the workflow run. These packages are unsigned; macOS Gatekeeper and Windows SmartScreen may show warnings. On first launch after upgrading from the development identifier, Chrona takes a consistent SQLite backup and copies cached thumbnails from the old app-data directory; it leaves the old data in place.

For a local native package, install the platform prerequisites above and run:

```bash
npm ci
npm run tauri -- build
```

Tauri writes the platform bundle under `src-tauri/target/release/bundle`. The CI matrix currently builds the macOS Intel, Windows x64, and Ubuntu 22.04 packages. Build on an Apple Silicon Mac for a native Apple Silicon package; cross-architecture macOS packaging is not currently part of CI.
