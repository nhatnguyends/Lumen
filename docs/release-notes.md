Lumen 0.2.0 hardens YouTube Music playback and 404/redirect recovery across all supported browsers, adds WebP artwork support and SMTC stability fixes, eliminates duplicate startup conflicts, and adds graceful Windows session shutdown:

- **YouTube Music 404 / Redirect & Playback Recovery**: Instant background cold-start & track-skip playback (using `--autoplay-policy=no-user-gesture-required`, a non-minimized off-screen background host keeping the Taskbar icon clickable, and a bounded `video.play()` trigger), suppress YouTube Music's `beforeunload` close confirmation prompt, detect on-origin 404/unavailable pages and off-origin redirects (sign-in/consent/`chrome-error://`), stop freezing stale `playing` snapshots, display errors across all widget designs (`Cover Flow`, `Compact`, `Turntable`, `Orbit`, `Disc`), reload broken pages on Browse, clear stale cross-profile resume URLs when switching browsers, retry tracks without stale playlist IDs, prevent orphaned background browsers/CDP sessions, replace localhost bootstrap history entry 0, add crash-restore suppression flags, prefer versioned Opera binaries, and scope the favicon observer to `document.head`.
- **Artwork WebP Support & SMTC Stability**: Enable native WebP decoding (`image` `webp` feature), validate artwork payloads before caching and auto-clean corrupt `.img` files, and stop 400ms SMTC missing-artwork retry storms after cache pruning.
- **Startup Deduplication & Graceful Shutdown**: Prevent `HKCU\...\Run\Lumen` from recreating when Fast Startup / Task Scheduler is active, auto-migrate legacy `v0.1.8` elevated (`/RL HIGHEST`) scheduled tasks to `/RL LIMITED` without extra UAC prompts, and handle `WM_QUERYENDSESSION`/`WM_ENDSESSION` so Windows shutdown/restart saves state and closes the Music browser cleanly.

Optional Python entry points remain available:

- `python runtime/launch_lumen.py`
- Double-click `runtime/Launch Lumen.pyw` with Python associated to `.pyw`.

Python 3.10+ must be installed for this optional method. No pip packages or
build tools are needed. Both entry points launch the same native `Lumen.exe`;
keep the full ZIP extracted. This does not change Defender or enterprise policy.
Direct `Lumen.exe` launch remains available without installing Python.

**Portable:** download `Lumen-0.2.0-windows-x86_64.zip`, extract the complete ZIP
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
