import { stat } from "node:fs/promises";
import { dirname } from "node:path";
import type { ChildProcess } from "node:child_process";

interface Reader {
  stdout(bytes: Buffer): void;
  stderr(bytes: Buffer): void;
  error(error: Error): void;
  close(): void;
}

/** Keep only the pipe listeners between saves. The reader, its output,
 * previous page, cancellation signal and timers belong to one request. */
export class PreviewPipe {
  reader?: Reader;
  private stopped = false;

  constructor(readonly child: ChildProcess) {
    if (!child.stdout || !child.stderr) throw new Error("Could not open lq output pipes.");
    child.stdout.on("data", (bytes: Buffer) => this.reader ? this.reader.stdout(bytes) : this.stop());
    child.stderr.on("data", (bytes: Buffer) => this.reader ? this.reader.stderr(bytes) : this.stop());
    child.on("error", error => this.reader ? this.reader.error(error) : this.stop());
    child.once("close", () => {
      this.stopped = true;
      this.reader?.close();
    });
    // The worker may have exited just before a new request was written.
    child.stdin?.on("error", () => this.stop());
  }

  get ready(): boolean {
    return !this.stopped && !!this.child.stdin?.writable;
  }

  refresh(request: object): void {
    const stdin = this.child.stdin;
    if (!stdin?.writable) return this.stop();
    stdin.write(JSON.stringify(request) + "\n");
  }

  stop(): void {
    if (this.stopped) return;
    this.stopped = true;
    this.child.kill();
  }
}

interface Key {
  root: string;
  identity: string;
}

// Only share the same executable, saved document, working directory and
// private asset root. A replacement binary takes effect on the next save.
export async function processKey(exe: string, file: string, dir: string): Promise<Key | undefined> {
  try {
    const [bin, cwd] = await Promise.all([stat(exe, { bigint: true }), stat(dirname(file), { bigint: true })]);
    const identity = JSON.stringify([exe, file, bin.dev, bin.ino, bin.size, bin.ctimeNs, bin.mtimeNs,
      cwd.dev, cwd.ino].map(String));
    return { root: dirname(dir), identity };
  } catch {
    // Start a fresh process to get the normal launch diagnostic.
    return undefined;
  }
}

/** One idle child at most across every document and split in this window.
 * In-flight renders of different documents never wait on one another. */
export class PreviewProcesses {
  private idle?: {key: Key; pipe: PreviewPipe; timer: NodeJS.Timeout};
  private disposed = false;

  constructor(private readonly idleMs = 1500) {}

  take(key: Key): PreviewPipe | undefined {
    const idle = this.idle;
    if (!idle) return;
    if (!idle.pipe.ready || idle.key.root !== key.root || idle.key.identity !== key.identity) {
      this.close();
      return;
    }
    this.idle = undefined;
    clearTimeout(idle.timer);
    return idle.pipe;
  }

  keep(key: Key, pipe: PreviewPipe): void {
    this.close();
    if (this.disposed || !pipe.ready) return pipe.stop();
    const timer = setTimeout(() => this.close(), this.idleMs);
    this.idle = { key, pipe, timer };
  }

  close(root?: string): void {
    const idle = this.idle;
    if (!idle || (root && idle.key.root !== root)) return;
    this.idle = undefined;
    clearTimeout(idle.timer);
    idle.pipe.stop();
  }

  dispose(): void {
    this.disposed = true;
    this.close();
  }
}
