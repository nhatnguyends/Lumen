Lumen 0.2.5 fixes Sticky Notes multi-DPI font scaling, hit-testing, and Liquid Glass corner geometry across heterogeneous displays:

- **Sticky Notes Uniform Multi-DPI Font & Caret Alignment**: Fixed `RichEditRasterizer`, inline `Editor`, and floating `Popout` RichEdit DPI scaling so idle cards, hover previews, active inline editing, caret positioning (`EM_POSFROMCHAR`), and mouse click hit-testing (`EM_CHARFROMPOS`) remain 1:1 consistent across portrait, low-res 100%, 150%, and 4K 200% displays.
- **Sticky Notes Cross-DPI Lifecycle Recovery**: Recreates `RichEditRasterizer` and `Popout` RichEdit controls and refreshes cached cards/text automatically on `WM_DPICHANGED`, `WM_DISPLAYCHANGE`, and monitor transitions.
- **Liquid Glass Multi-DPI Corner Fix**: Updated `Glass::apply_liquid_glass_impl` to use the pane's actual `fusion::pane_dpi(hwnd)` instead of the primary display's `self.dpi`, eliminating corner gaps on secondary monitors with different DPI scaling (e.g., FHD 100%).

Optional Python entry points remain available:

- `python runtime/launch_lumen.py`
- Double-click `runtime/Launch Lumen.pyw` with Python associated to `.pyw`.

Python 3.10+ must be installed for this optional method. No pip packages or
build tools are needed. Both entry points launch the same native `Lumen.exe`;
keep the full ZIP extracted. This does not change Defender or enterprise policy.
Direct `Lumen.exe` launch remains available without installing Python.

**Portable:** download `Lumen-0.2.5-windows-x86_64.zip`, extract the complete ZIP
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
