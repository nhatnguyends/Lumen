Lumen 0.2.7 upgrades the App Dock pointer interaction with a smoothly gliding hover highlight, immediate icon glide zoom and luminous glow, and an edgeless click/launch state:

- **Smooth Gliding App Dock Hover Highlight**: Single wallpaper-derived glass highlight that glides smoothly between tiles (200 ms ease-out, 95% glide squeeze, 105 ms ease-out-quart arrival zoom-in), persists across gaps/headers, fades smoothly on entry/exit, works at 0% dock opacity and strong tints, and fades cleanly at scroll edges with zero per-frame GDI+ allocations.
- **Immediate Icon Glide Zoom & Luminous Glow**: Icons zoom smoothly as the pointer glides across tiles (105 ms ease-out-cubic in, 220 ms smoothstep out) accompanied by a cached hue-preserving luminous icon glow that fades in and out with icon zoom.
- **Edgeless Button-Sized Click & Launch State**: Replaced the inner hard-edged click/launch/popup border overlay with a soft, edgeless accent tint and radial glow matched to the hover highlight button bounds.

Optional Python entry points remain available:

- `python runtime/launch_lumen.py`
- Double-click `runtime/Launch Lumen.pyw` with Python associated to `.pyw`.

Python 3.10+ must be installed for this optional method. No pip packages or
build tools are needed. Both entry points launch the same native `Lumen.exe`;
keep the full ZIP extracted. This does not change Defender or enterprise policy.
Direct `Lumen.exe` launch remains available without installing Python.

**Portable:** download `Lumen-0.2.7-windows-x86_64.zip`, extract the complete ZIP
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
