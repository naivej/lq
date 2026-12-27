# LyXServer and refresh

Read the active `refresh` setting before editing. Keep the user's choice. Grouping commands is never a reason to change it.

| Mode | What happens for each mutation |
| --- | --- |
| `none` | lq edits the saved file. LyX can detect the external change later. |
| `reload` | lq writes the file, then requests a reload. LyX may still have unsaved changes. |
| `save-reload` | lq asks LyX to switch to the target and save it before editing, then requests a reload after writing. A clean document may have Save disabled. |

## Before the next write

With `save-reload`, the next save could overwrite the previous edit if LyX still holds a different version. An `lq read` checks disk only. If the open document has unsaved changes, the initial inspection may already be out of date. Recheck affected targets after saving that work, especially positional selectors.

Group independent reads and combine changes in one mutation where practical. Run separate mutations one at a time unless the caller can check the result and editor state between them.

- **Normal continuation.** Continue when the target is current in LyX, no dialog or competing edit intervened, and the next selector still applies. An occurrence count from `set --find` is separate from a refresh warning.
- **`REFRESH_PRE_ERROR`.** lq stopped before applying this edit. Check the target is open and fix the reported switch, connection or save problem. Recheck the saved text before retrying.
- **Missing save reply.** lq can proceed after sending the save. Pause and compare the open document with the saved file before deciding whether anything needs repeating.
- **Failed, unsent or unconfirmed reload.** The disk edit may already be complete. Pause further writes, including undo. Check the named document in LyX against the saved text. Resolve any difference before continuing.

In either reload mode, inspect any reload or revert prompt. **Cancel** preserves unsaved work in LyX. LyX can acknowledge a request even after cancellation. If the editor is still out of date, preserve any unsaved work before reloading the saved file. Never force a reload to clear a prompt.

## Connection problems

1. Confirm the target file is open in the intended [LyX instance](LyX_GUI.md). Wait for startup to finish. `lq init --refresh save-reload` changes the setting and probes reachability. The probe does not establish that the file is open.
2. Check `LYXSOCKET` and the active LyX preferences. On Windows the usual pipe name is `%APPDATA%\LyX2.5\lyxpipe`. Prefer lq's own discovery to constructing pipe paths in a shell.
3. Check that LyXServer is enabled. If its pipe preference is empty, configure it with authorization and restart LyX after protecting open documents. On Windows, replies can be lost even when a command ran. Inspect the actual state before retrying.
