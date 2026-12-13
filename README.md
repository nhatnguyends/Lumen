# Lumen

Native Rust desktop widgets for Windows: App Dock, Clock, Calendar, YouTube
Music, Notes and Control Center. Widget UI shares one Rust/Win32 process and
wallpaper compositor. The Electron app and its build/runtime dependencies have
been removed.
<img width="2924" height="2049" alt="Screenshot 2026-11-14 161211" src="https://github.com/user-attachments/assets/ccbef8d7-cb1e-4c35-8aa2-b4555318dd53" />
<img width="3158" height="2145" alt="Screenshot 2026-11-14 161735" src="https://github.com/user-attachments/assets/47d6478b-1a1d-46fc-a906-dcbb97e97a20" />
<img width="1284" height="1375" alt="20261114_152447 1" src="https://github.com/user-attachments/assets/7684e98f-1526-4447-95aa-6409b440589c" />



## Portable download

Download `Lumen-<version>-windows-x86_64.zip` from
[GitHub Releases](https://github.com/nhatnguyends/Lumen/releases), extract the
whole archive to a writable folder, and open **Lumen.exe**. The native portable
edition runs natively without external runtimes: Python, Node, Rust and Visual Studio do not
need to be installed. Music playback uses installed Chrome or Edge and internet;
the other widgets do not require a browser. No Electron or WebView runtime is used.

The initial target is Windows 10/11 **x64**. Native ARM64 and 32-bit builds are
not supplied, and cross-machine compatibility still needs broader testing.
The binary is currently unsigned. Keep all extracted files together and use
a writable user folder rather than Program Files. Data stays in `config/` beside
the executable. Start with Windows defaults on and can be disabled in General
Settings. Launch once after moving the folder to refresh the startup path.

General Settings > Updates checks official stable releases, downloads and
verifies the portable ZIP, then restarts to apply it. Clicking **Update** in
the system tray menu opens General Settings scrolled directly to the Updates
section. Network work runs away from
the UI thread. Updates preserve `config/` and keep file backups in
`config/updates/`. Modified app files cause an update to stop rather than overwrite
local edits. GitHub HTTPS release metadata/digests provide integrity; this is not
an independently signed update feed. All six native widget implementations
currently update together with Lumen. Independent binary plugins remain planned.
Tray registration and startup tasks handle Explorer restarts and medium-integrity
shell launch cleanly across both standard and elevated sessions.

## Optional Python launch (portable)

The portable ZIP also includes optional Python entry files: run
`python runtime/launch_lumen.py` from its extracted folder, or double-click
`runtime/Launch Lumen.pyw` if Python is associated with `.pyw` files. This option
requires installed Python 3.10+ but no pip packages, Rust or build tools. It still
launches the same Rust `Lumen.exe` and does not change Windows security checks.
Keep the executable and all runtime files together. Launcher logs are written
to `config/logs/python-launcher.log`.

## Run from source

Build prerequisites: Rust MSVC, Visual Studio C++ Build Tools, and Python 3.10+ (for source safety checks and packaging scripts).

Build and run in release mode:

```text
python scripts/check_safe.py
cargo build --release --locked --manifest-path native-dock/Cargo.toml
.\native-dock\target\release\lumen.exe
```

Local release builds output to `native-dock/target/release/lumen.exe` (debug builds to `native-dock/target/debug/lumen.exe`). Always stop any running `lumen.exe` instance before rebuilding, then launch it again afterwards. Portable packaging uses a separate static-CRT build under `native-dock/target/portable-debug/`, writing ZIPs under `share/`; no installer is generated.
YouTube Music playback runs natively in Rust against an owned Chromium profile (Brave, Chrome, Edge, Cốc Cốc, Vivaldi, or Opera) over DevTools pipes, with an optional **Compatibility mode (No-CDP / SMTC)** toggle and automatic fallback if YouTube interrupts playback mid-track; widget windows remain Rust. See [Music](docs/youtube-music.md).

## Widgets

Open the native tray menu to show the widget manager. General Settings organizes
visual appearance controls (**Background**: blur size, frosted glass and liquid
glass) at the top and groups remaining options under **Misc**. Every widget has
an On/Off switch and independent settings. Appearance, size and position are
remembered, kept inside the active monitor work area, and automatically rescale
live when display resolution or DPI scaling changes.
Widgets snap and fuse smoothly when moved or resized adjacent to one another; a
shared drag-to-unfuse threshold (`16` DIP) prevents accidental separation on brief
clicks when dragging a widget or grabbing a fused border to resize, and overlapping
another widget onto an already fused group leaves the existing fused group intact.
When multi-monitor duplication is enabled, each selected display runs independent
widget windows scaled to its own native DPI with isolated hover/click states,
per-monitor fusion and per-display saved position and size, while keeping notes,
App Dock item order and groups, Control Center items and per-widget settings
synchronized two-way from a shared source.
Packages live in `widgets/<id>/native/`; see [package development](widgets/README.md).

App Dock preserves live cursor hover highlights during 120Hz scrolling, keeps
the right-clicked tile visibly selected while its context menu is open, dismisses
context menus cleanly on any outside click, supports sorting and multi-selection
grouping/ungrouping/removal, and integrates Windows Shell actions (**Copy**,
**Cut**, **Delete** to Recycle Bin, **Reveal in Explorer**, and **Properties**)
plus Recycle Bin empty/full custom icons and persistent exclusion for hidden
Desktop-synced items. Launched icons animate with a curved 200% zoom-and-fade
burst. Icon groups that span multiple lines share a single unified rounded
background contour, prefer staying horizontal with the fewest rows while packing
cleanly into rectangular blocks, and extract/trim Windows icons cleanly for
consistent sizing across systems.

YouTube Music provides Coverflow and compact layouts, pop-out mode, instant
background playback, queue browsing, WebP/SMTC artwork sync, per-browser
selection, native `beforeunload` close handling without JS prototype hooks, and
**Compatibility mode (No-CDP / SMTC)** for debugger-free playback via Windows
SMTC. Sticky Notes supports pop-out windows and dedicated per-note folder
storage with automatic note and image cleanup on deletion. All native widgets
and settings views run a 120Hz VSync frame loop with non-blocking tray menus
and automatic stale-frame recovery.

Control Center groups displays, audio outputs and microphones into one control
per family. Device names lead each row; newly connected devices appear in the
corresponding group. Main Display is identified with a disabled gray toggle.
Volume and microphone volume include mute on the icon. Edit supports drag/drop,
rename and remove. Add opens a separate searchable visual control manager and
keeps the widget geometry. Small layouts retain labels and scroll horizontally.
Visible draggable scrollbars indicate overflow; edge fades appear only where
more content remains. Soft Violet uses the raised pale glass material.

## Checks

```text
python scripts/check_safe.py
python -m unittest discover -s scripts -p "test_check_safe.py"
python -m unittest test_startup_windows
cargo test --locked --manifest-path native-dock/Cargo.toml
```

Settings live in `config/`. Legacy settings are retained for import; removing
Electron does not delete widget data or browser sign-in profiles.

## Credits and license

Created by **Nhat Ng**. Copyright © 2026 Nhat Ng.
Lumen's original source is licensed under [MIT](LICENSE.txt).

Thank you to the developers and contributors behind Rust, windows-rs, resvg,
tiny-skia, image, Serde, RustCrypto, zip-rs, Lucide, Feather, Python and all
transitive dependencies.
See [Credits](CREDITS.md) and the [third-party inventory](LICENSES/THIRD-PARTY-NOTICES.md).
Full license texts are included under `LICENSES/` in source and portable packages.
General Settings → Credits & licenses opens the acknowledgements.
Third-party components keep their own licenses; Lumen's MIT license does not replace them.
