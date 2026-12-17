import type { ErrorCode } from "./types.ts";

/** Throw from a handler to answer with a contract error; any other thrown value becomes `internal`. */
export class PluginError extends Error {
  readonly code: ErrorCode;
  readonly retryAfterSec: number | undefined;

  constructor(code: ErrorCode, message: string, options: { retryAfterSec?: number } = {}) {
    super(message);
    this.name = "PluginError";
    this.code = code;
    this.retryAfterSec = options.retryAfterSec;
  }
}
