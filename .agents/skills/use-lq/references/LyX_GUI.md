# LyX GUI (open/close for LyXServer)

The LyX GUI hosts LyXServer. The agent opens and closes LyX itself — no human is required; a window appears on the user's screen, which is expected.

### Open GUI and LyXServer

```bash
"{lyx}" doc.lyx                          # open lyx file in GUI: launching the LyX binary starts LyXServer by default
"{lyx}" -r doc.lyx                       # reuse running instance
```

Omit `-batch` (batch runs headless and exits). Wait for LyX to finish starting before dispatching refresh. If LyXServer is unreachable after launch, stop and ask the user — do not invent LFUN workarounds. For refresh modes and can't-connect troubleshooting, see [`LyXServer.md`](LyXServer.md).

### Close LyX (for a fresh session)

Close a LyX session you started through **File → Exit**. Resolve any save or reload dialogs for each open document. A successful lq edit can leave other documents with unsaved text. If a disposable test instance is unresponsive, use its recorded process ID to close that instance. To start a fresh session, open the file again. [LyXServer refresh warnings](LyXServer.md)
