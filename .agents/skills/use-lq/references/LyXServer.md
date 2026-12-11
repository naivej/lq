# LyXServer and refresh

LyXServer is optional. `lq init --refresh reload` writes the edit, then asks LyX to reload the file. `lq init --refresh save-reload` first asks LyX to save the target document. The edit stops if LyX reports a switch or save error, if the switch cannot be confirmed, or if the save cannot be sent. When only the save reply is missing, `lq` warns and proceeds. With `lq init --refresh none`, LyX can detect externally changed files itself.

In either reload mode, LyX can ask whether to discard unsaved edits. If `lq` says the file was written but the reload was unconfirmed, check LyX for a reload or revert dialog. Verify the document named in the dialog and choose **Cancel** to keep unsaved edits in LyX. LyX can acknowledge the request even after you choose Cancel. Check the open document when you need to verify what the editor displays.

To use `save-reload`, start LyXServer yourself: open the target file in the GUI with `"{lyx}" <file>` (omit `-batch`; see [`LyX_GUI.md`](LyX_GUI.md) "Open GUI and LyXServer"). No human is required — a window appears on the user's screen, which is expected. LyXServer is on by default; a cleared `\serverpipe` preference (enable once in Preferences, then restart) is the only way it stays off.

On Windows, if the LyX version is not patched with a bug fix, LyXServer's response delivery could be unreliable. But a lost confirmation does not mean the command failed. `lq` distinguishes dispatched, confirmed, and errored outcomes as a safety net, so an unconfirmed refresh is treated as a warning when it is safe to proceed.

Genuine can't-connect, in order of likelihood:
1. **Wrong user dir** — `$LYXSOCKET` (override) else `%APPDATA%\LyX2.5\lyxpipe`, only if that dir exists AND `LyX.exe` is in `tasklist`.
2. **Shell-escaping trap** — inline PowerShell/bash mangles `\\.\pipe\` → use lq's own detection / script files.
3. **Server not enabled** (rare) — `\serverpipe` preference empty; enable once in the GUI + restart.

`lq init --refresh save-reload` checks whether the server can be reached while setting the refresh mode. `REFRESH_PRE_ERROR` can mean a connection failure, a missing switch confirmation, or a switch or save error. Read the error before retrying the edit.
