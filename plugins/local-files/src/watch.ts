import { watch } from "node:fs";
import type { FSWatcher } from "node:fs";
import { sep } from "node:path";

/** Quiet time after the last file system event before the collected paths are handed on. */
export const QUIET_MS = 300;
/** Longest a busy folder (a copy in progress) holds back its changes. */
const MAX_WAIT_MS = 2000;

/**
 * Watches one granted folder and everything below it. Events are only hints: the paths they name (`/`-separated,
 * relative to the folder; "" for the folder itself or when the platform does not say) are collected and handed to
 * `changed` once the folder has been quiet for QUIET_MS, and the caller rereads them. `lost` is called once if the
 * watch ends on its own (the folder was moved or deleted, or the platform gave up), after which nothing more is reported.
 */
export class FolderWatcher {
  readonly #watcher: FSWatcher;
  readonly #paths = new Set<string>();
  #quiet: NodeJS.Timeout | undefined;
  #deadline: NodeJS.Timeout | undefined;
  #closed = false;

  constructor(path: string, changed: (paths: string[]) => void, lost: () => void) {
    const flush = () => {
      clearTimeout(this.#quiet);
      clearTimeout(this.#deadline);
      this.#quiet = this.#deadline = undefined;
      const paths = [...this.#paths];
      this.#paths.clear();
      if (paths.length > 0 && !this.#closed) changed(paths);
    };
    const end = () => {
      if (this.#closed) return;
      this.close();
      lost();
    };
    this.#watcher = watch(path, { recursive: true, persistent: false }, (_event, name) => {
      this.#paths.add(name ? String(name).split(sep).join("/") : "");
      clearTimeout(this.#quiet);
      this.#quiet = setTimeout(flush, QUIET_MS);
      this.#deadline ??= setTimeout(flush, MAX_WAIT_MS);
    });
    this.#watcher.on("error", end);
    this.#watcher.on("close", end);
  }

  close() {
    if (this.#closed) return;
    this.#closed = true;
    clearTimeout(this.#quiet);
    clearTimeout(this.#deadline);
    this.#watcher.close();
  }
}
