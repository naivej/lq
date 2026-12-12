# LyXServer and refresh

LyXServer is optional. `reload` is best-effort (warns after writing if reload fails or goes unconfirmed); `save-reload` stops before writing with `REFRESH_PRE_ERROR` on a connection failure, missing switch confirmation, or switch/save error, and warns if only the save reply is missing (`lq help init`). Setting `lq init --refresh save-reload` only probes reachability and warns if unreachable — read any later `REFRESH_PRE_ERROR` before retrying.

In either reload mode, LyX can ask whether to discard unsaved edits. If `lq` says the file was written but the reload was unconfirmed, check LyX for a reload or revert dialog. Verify the document named in the dialog and choose **Cancel** to keep unsaved edits in LyX. LyX can acknowledge the request even after you choose Cancel. Check the open document when you need to verify what the editor displays.

To use `save-reload`, start LyXServer yourself: open the target file in the GUI with `"{lyx}" <file>` (omit `-batch`; see [`LyX_GUI.md`](LyX_GUI.md) "Open GUI and LyXServer"). No human is required — a window appears on the user's screen, which is expected. LyXServer is on by default; a cleared `\serverpipe` preference (enable once in Preferences, then restart) is the only way it stays off.

On Windows without the local response-delivery patch, LyXServer confirmations can be dropped even though the command executed — `lq` treats an unconfirmed refresh as a warning whenever proceeding is safe.

Genuine can't-connect, in order of likelihood:
1. **Wrong user dir** — `$LYXSOCKET` (override) else `%APPDATA%\LyX2.5\lyxpipe`, only if that dir exists AND `LyX.exe` is in `tasklist`.
2. **Shell-escaping trap** — inline PowerShell/bash mangles `\\.\pipe\` → use lq's own detection / script files.
3. **Server not enabled** (rare) — `\serverpipe` preference empty; enable once in the GUI + restart.
