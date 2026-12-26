import * as vscode from "vscode";
import { AdapterError } from "./previewSession";
import { fsPathKey } from "./fsPath";
import { ensureManagedLq } from "./lqEnsure";
import {
  UNSET_LQ_MESSAGE,
  formatUnmanagedLqLoadedMessage,
  managedEnsureTarget,
  resolveLqBinary,
  sameExecutable,
} from "./lqResolve";

function readLqPathSetting(documentUri?: vscode.Uri): string {
  return vscode.workspace
    .getConfiguration("lyx-preview", documentUri)
    .get<string>("lqPath")
    ?.trim() ?? "";
}

function readUnmanagedLqPathSetting(documentUri?: vscode.Uri): string {
  return vscode.workspace
    .getConfiguration("lyx-preview", documentUri)
    .get<string>("unmanagedLqPath")
    ?.trim() ?? "";
}

/**
 * Path to spawn for Preview (DL155 / DL035).
 * Throws AdapterError MISSING_BINARY when unmanaged file is missing and `lqPath` is empty.
 */
export function discoverLqBinary(documentUri?: vscode.Uri): string {
  const resolved = resolveLqBinary(
    readLqPathSetting(documentUri),
    readUnmanagedLqPathSetting(documentUri),
  );
  if (resolved.kind === "unset") {
    throw new AdapterError("MISSING_BINARY", UNSET_LQ_MESSAGE);
  }
  return resolved.path;
}

let unmanagedLoadedToastShown = false;
// Share successful and pending checks per install target. A request in another
// workspace folder must not satisfy a different target's readiness check.
const checks = new Map<string, Promise<void>>();

async function checkManaged(target: string): Promise<void> {
  await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Notification, title: "LyX Preview", cancellable: false },
    async progress => {
      const result = await ensureManagedLq(target, { onProgress: message => progress.report({ message }) });
      if (result.updated) void vscode.window.showInformationMessage("lq is ready to use.");
    },
  );
}

function reportFailure(error: unknown): void {
  const message = error instanceof Error ? error.message : String(error);
  void vscode.window.showErrorMessage(`lq update failed: ${message}`);
}

/** Maintain lqPath even when the local developer build is preferred (DL034).
 * Only callers that will actually run the managed file need to await it. */
export async function ensureCompanionLq(documentUri?: vscode.Uri): Promise<void> {
  const lqPath = readLqPathSetting(documentUri);
  const resolved = resolveLqBinary(lqPath, readUnmanagedLqPathSetting(documentUri));
  if (resolved.kind === "unmanaged" && !unmanagedLoadedToastShown) {
    unmanagedLoadedToastShown = true;
    void vscode.window.showInformationMessage(formatUnmanagedLqLoadedMessage(resolved.path));
  }
  const target = managedEnsureTarget(lqPath);
  if (!target) return;
  if (resolved.kind === "unmanaged") {
    try {
      if (sameExecutable(target, resolved.path)) return;
    } catch (error) {
      // If the identity check fails, leave both paths alone.
      reportFailure(error);
      return;
    }
  }
  const key = fsPathKey(target);
  let check = checks.get(key);
  if (!check) {
    check = checkManaged(target);
    checks.set(key, check);
    void check.catch((error: unknown) => {
      checks.delete(key);
      reportFailure(error);
    });
  }
  if (resolved.kind !== "unmanaged") await check;
}
