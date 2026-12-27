# LyX GUI and LyXServer

Use the GUI when the task needs the open document or LyXServer. Use [headless LyX](LyX_Headless.md) for file conversion and export.

## Open the target

If the correct document is already open, use that session. Otherwise, opening the file in LyX brings up a visible window. To reuse a running instance, use `lyx -r "paper.lyx"` or the installed executable's full path. Omit `-batch`. Wait for startup and check the document path before editing.

If refresh fails, follow [LyXServer troubleshooting](LyXServer.md#connection-problems). Keep unsaved editor changes intact. Opening another instance may leave lq connected to the first one.

## Finish

Leave existing windows open. Close only documents or disposable sessions you opened for the task, after checking for unsaved work. A reused instance may contain unrelated documents. Use **File → Exit** only for a dedicated session that can safely close.
