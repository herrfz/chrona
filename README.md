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
- Linux: install GTK3, WebKitGTK, AppIndicator, librsvg, and libappindicator development packages for your distribution.

External HEIC and video decoding support is not yet implemented. HEIC images and unsupported codecs require OS-native or FFmpeg-based fallback processing in later phases.
