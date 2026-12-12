Lumen 0.2.3 hardens YouTube Music playback against ~1-minute player errors, adds forensic diagnostics, and introduces a zero-debugger Compatibility mode:

- **Clean CDP Session & Native Close Prompt Handling**: Removed injected `Page.addScriptToEvaluateOnNewDocument` scripts (eliminating JS prototype tampering) and handled `beforeunload` close dialogs natively via `Page.javascriptDialogOpening` / `Page.handleJavaScriptDialog`, added `Referrer-Policy: no-referrer` on the bootstrap server, and throttled `Network.getCookies` checks.
- **Compatibility Mode (No-CDP / SMTC) & Auto-Fallback**: Added a **Compatibility mode (No-CDP / SMTC)** toggle in Music Settings and automatic fallback on mid-playback YouTube errors (~1:00) that opens YouTube Music cleanly in the user's normal browser profile without debugger attachment and switches controls/metadata to Windows SMTC.
- **Visible Error Detection & Forensic Diagnostics**: Fixed multi-element visible error detection (`findVisibleError`) so hidden DOM nodes cannot mask active player errors, and logged sanitized player debug telemetry (`diag`) to `logs/lumen.log` when playback errors occur.

Optional Python entry points remain available:

- `python runtime/launch_lumen.py`
- Double-click `runtime/Launch Lumen.pyw` with Python associated to `.pyw`.

Python 3.10+ must be installed for this optional method. No pip packages or
build tools are needed. Both entry points launch the same native `Lumen.exe`;
keep the full ZIP extracted. This does not change Defender or enterprise policy.
Direct `Lumen.exe` launch remains available without installing Python.

**Portable:** download `Lumen-0.2.3-windows-x86_64.zip`, extract the complete ZIP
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
