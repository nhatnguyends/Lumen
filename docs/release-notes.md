Lumen 0.2.6 fixes portable/CI root resolution, guards source checkouts against self-update overwrites, and improves widget discovery diagnostics:

- **Portable & CI Build Root Resolution**: Fixed `model::root()` so portable/CI-built `Lumen.exe` binaries resolve the active directory containing `lumen-portable.json` or `widgets/launcher/widget.json` from `exe.parent()` and ancestor directories instead of falling back to a stale compile-time `CARGO_MANIFEST_DIR` (preventing missing widgets and App Dock pinned apps after updates/reboots).
- **Source-Checkout Updater Guard**: Blocked and hid in-app self-update staging/apply inside source checkouts (`native-dock/Cargo.toml` present) so dev builds are never overwritten by portable release binaries, and improved `update::dispatch` logging and relaunch handling.
- **Widget Discovery & Startup Hardening**: Added `discovery_error` logging and an inline Lumen Settings notice when `widgets/` is missing or empty, and removed retired startup script gates around Windows startup registration.

Optional Python entry points remain available:

- `python runtime/launch_lumen.py`
- Double-click `runtime/Launch Lumen.pyw` with Python associated to `.pyw`.

Python 3.10+ must be installed for this optional method. No pip packages or
build tools are needed. Both entry points launch the same native `Lumen.exe`;
keep the full ZIP extracted. This does not change Defender or enterprise policy.
Direct `Lumen.exe` launch remains available without installing Python.

**Portable:** download `Lumen-0.2.6-windows-x86_64.zip`, extract the complete ZIP
to a writable user folder and run `Lumen.exe`. Python, Node, Rust and Visual
Studio do not need to be installed. The Music runtime is included; playback
requires installed Brave, Chrome or Edge and an internet connection.

**Updates:** General Settings → Updates checks this repository's stable releases,
verifies the portable archive and applies it at restart. Config, notes, browser
profile and layout are preserved. Startup with Windows is enabled by default
and can be disabled in General Settings.

All six widget packages are included in source under `widgets/`. They currently
compile and update together; individual binary plugin installation is not yet
supported. The source ZIP requires the documented development toolchain.

Initial target: Windows 10/11 x64; no native ARM64 or 32-bit build. This is an
early, unsigned portable build. Broader testing on other PCs is still needed.
No Electron, WebView, installer or personal config is included.
