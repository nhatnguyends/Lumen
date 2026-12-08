Lumen 0.1.19 polishes App Dock hover zoom rendering for crisp, jitter-free 120Hz animation with zero horizontal shift, adds persistent App Dock sorting, and refines compact header spacing:

- **Crisp, Anti-Aliased App Dock Hover Zoom**: High-resolution Lanczos3 icon sprites and 2x supersampled grayscale DirectWrite label sprites (`1x` optical size + `D2D1Matrix3x2F::scale(2.0, 2.0)` downsampled 2x) with area-weighted smooth scaling (`Target::draw_area` / `Batch::blit_scaled_smooth`), eliminating blurriness, aliasing, and ClearType shimmer during 120Hz hover animations.
- **Zero Horizontal Shift & Stable Truncated Labels**: Matched hovered icon/label pixel parity (`same_parity_px`) and anchored hover scaling to the resting pixel-snapped center (`anchor_cx`), preventing 1-pixel horizontal drift across DPIs and columns, while locking resting ellipsis truncation (`Canvas::fit_label`) so long app names do not expand or jitter on hover.
- **App Dock Sorting & Compact Header Spacing**: Added persistent App Dock sorting options (`Manual`, `Name`, `Date modified`, `Type`, `Size` with `Ascending` / `Descending` order) in App Dock Settings, applied automatically after edits/grouping, and refined compact App Dock toolbar and grid top spacing.

Optional Python entry points remain available:

- `python runtime/launch_lumen.py`
- Double-click `runtime/Launch Lumen.pyw` with Python associated to `.pyw`.

Python 3.10+ must be installed for this optional method. No pip packages or
build tools are needed. Both entry points launch the same native `Lumen.exe`;
keep the full ZIP extracted. This does not change Defender or enterprise policy.
Direct `Lumen.exe` launch remains available without installing Python.

**Portable:** download `Lumen-0.1.19-windows-x86_64.zip`, extract the complete ZIP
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
