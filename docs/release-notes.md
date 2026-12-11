Lumen 0.2.1 gives Sticky Notes its own dedicated notes & images folder (`config/notes/`), cleans up deleted note files and images immediately from disk, and polishes the Sticky Notes footer buttons:

- **Dedicated Sticky Notes Storage Folder & Backwards Compatibility**: Synced every note to its own `.txt` file under `config/notes/` with co-located note images (automatically migrating images from `config/notes-images/`), while preserving full backwards compatibility with `config/native-notes.json`, legacy `config/notes.json`, and legacy `config/notes-images/` fallback resolution.
- **Complete Note & Image Cleanup on Delete**: Deleting a note on the Sticky Notes widget (including active pop-out windows) now deletes both its `.txt` file and any unreferenced images from `config/notes/` (and legacy `config/notes-images/`) while keeping images still referenced by other notes intact.
- **Sticky Notes Footer Polish**: Updated the Open folder button to an icon-only button opening `config/notes/` with hover and clicked pill states matching the rest of the widget, and replaced the Undo glyph with a thicker vector icon toned to match the Open folder button.

Optional Python entry points remain available:

- `python runtime/launch_lumen.py`
- Double-click `runtime/Launch Lumen.pyw` with Python associated to `.pyw`.

Python 3.10+ must be installed for this optional method. No pip packages or
build tools are needed. Both entry points launch the same native `Lumen.exe`;
keep the full ZIP extracted. This does not change Defender or enterprise policy.
Direct `Lumen.exe` launch remains available without installing Python.

**Portable:** download `Lumen-0.2.1-windows-x86_64.zip`, extract the complete ZIP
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
