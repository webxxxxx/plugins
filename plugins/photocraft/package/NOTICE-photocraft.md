# Third-party notices

This package redistributes **PhotoCraft** binaries and its WebASM site:

- Project: https://github.com/storytold/photocraft
- Version: 0.24.6
- License: MIT OR Apache-2.0 (see the project's `LICENSE-MIT` and `LICENSE-APACHE`)
- Redistributed files:
  - `payload/bin/photocraft-cli[.exe]` — the headless CLI, extracted unmodified from
    `photocraft-0.24.6-<platform>-...` (Windows/Linux) or
    `photocraft-cli-0.24.6-macos-universal.zip` (macOS).
  - `payload/web/web/` — the static WebASM site, extracted unmodified from
    `photocraft-web-0.24.6.zip`. That tree carries `LICENSE-APACHE`, `LICENSE-MIT`,
    `NOTICE` and `ATTRIBUTION.md` from the upstream release.

The exact asset names and SHA-256 digests are pinned in `prebuild.json` at the
plugin source root and copied into `payload/prebuild-info.json` at build time.

The plugin bridge itself (`payload/bin/photocraft` / `.exe`) is Apache-2.0,
copyright the svcd plugin authors.
