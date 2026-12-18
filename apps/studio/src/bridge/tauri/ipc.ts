import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;

/** The `{code, message}` a Rust command rejects with; anything else is a transport failure and keeps its own message. */
export function rejection(error: unknown): { readonly code: string | null; readonly message: string } {
  if (isRecord(error) && typeof error.message === "string") return { code: typeof error.code === "string" ? error.code : null, message: error.message };
  return { code: null, message: error instanceof Error ? error.message : String(error) };
}

/** Invokes a Tauri command and turns a rejection into the area's error with `toError(code, message)`. */
export async function call<T>(command: string, args: Record<string, unknown> | undefined, toError: (code: string | null, message: string) => Error): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    const { code, message } = rejection(error);
    throw toError(code, message);
  }
}

/** Wraps Tauri's async `listen` into the synchronous unsubscribe the bridges promise. */
export function subscribe<T>(event: string, listener: (payload: T) => void): () => void {
  let off: (() => void) | null = null;
  let cancelled = false;
  void listen<T>(event, ({ payload }) => listener(payload)).then((stop) => {
    if (cancelled) stop();
    else off = stop;
  });
  return () => {
    cancelled = true;
    off?.();
  };
}
