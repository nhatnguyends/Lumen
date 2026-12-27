# Lumen portable

Extract the entire ZIP to a writable folder, then double-click Lumen.exe.
No Python, Rust, Visual Studio or Node installation is needed. Music playback
runs natively in Rust and requires installed Chrome or Edge and internet access.
Other widgets do not require a browser.

Target: Windows 10/11 x64. ARM64 native and 32-bit builds are not provided.
This build has not yet been certified on a clean Windows VM or other PCs.

Keep the full folder together. User data is stored in config/ next to Lumen.exe.
Use a folder you can write to, such as Downloads or your user tools folder,
not Program Files. Settings enable Start with Windows by default; you can turn
it off. Moving the folder requires launching Lumen once to refresh that entry.

General Settings > Updates checks official GitHub Releases. Download update
then Restart and apply update. Settings, notes, browser profile and geometry
are preserved. All six native widget implementations update with the app.
Independent downloadable native plugins are not implemented yet.

The package is not code-signed. Windows may show an unknown-publisher warning.
Source and release notes: https://github.com/nhatnguyends/Lumen

Optional Python entry point (requires installed Python 3.10+):
Run `python runtime/launch_lumen.py`, or double-click `runtime/Launch Lumen.pyw`
if .pyw files are associated with Python. This starts the same Lumen.exe; keep
it and all runtime files. It does not change Defender or company security policy.
Logs: config/logs/python-launcher.log. No pip packages or source build required.

Lumen by Nhat Ng — copyright 2026 Nhat Ng. MIT License: LICENSE.txt.
Thanks to all upstream developers. General Settings > Credits & licenses opens
the acknowledgements; full third-party license texts and inventory are in LICENSES/.
Libraries/assets retain their own licenses, independently of Lumen's MIT license.
