import { useEffect, useState, useSyncExternalStore } from "react";
import { Glyph, type GlyphName } from "./Glyph";
import "./toast.css";

export type ToastTone = "info" | "success" | "failed";

export interface ToastInput {
  readonly tone: ToastTone;
  /** For a failure, the failing component by name ("Stems", "Library"). */
  readonly title: string;
  /** The short cause or result. */
  readonly detail?: string | undefined;
  /** One action ("Retry", "Details", "Open folder"). Running it dismisses the toast. */
  readonly action?: { readonly label: string; readonly run: () => void } | undefined;
  /** Milliseconds before it goes; failures stay until dismissed (DESIGN.md, States: never dismisses silently). */
  readonly timeoutMs?: number | undefined;
}

export interface Toast extends ToastInput {
  readonly id: number;
}

/** How long a notice stays, matching the hint bar's notification slot. */
export const TOAST_MS = 10_000;
/** Toasts shown at once; the rest wait their turn. */
export const TOAST_VISIBLE = 3;

/** The queue of toasts: a small store any code can push to and the `Toasts` region renders. */
export class ToastQueue {
  private items: readonly Toast[] = [];
  private next = 1;
  private readonly listeners = new Set<() => void>();

  push(input: ToastInput): number {
    const id = this.next;
    this.next += 1;
    this.items = [...this.items, { ...input, id }];
    this.emit();
    return id;
  }

  dismiss(id: number): void {
    if (!this.items.some((toast) => toast.id === id)) return;
    this.items = this.items.filter((toast) => toast.id !== id);
    this.emit();
  }

  clear(): void {
    this.items = [];
    this.emit();
  }

  readonly list = (): readonly Toast[] => this.items;

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private emit(): void {
    for (const listener of this.listeners) listener();
  }
}

const ICON: Readonly<Record<ToastTone, GlyphName>> = { info: "info", success: "check", failed: "error" };

function ToastCard({ toast, queue, paused }: { readonly toast: Toast; readonly queue: ToastQueue; readonly paused: boolean }) {
  const timeout = toast.tone === "failed" ? null : toast.timeoutMs ?? TOAST_MS;
  useEffect(() => {
    if (timeout === null || paused) return;
    const timer = setTimeout(() => queue.dismiss(toast.id), timeout);
    return () => clearTimeout(timer);
  }, [queue, toast.id, timeout, paused]);
  return (
    <li className="studio-toast" data-tone={toast.tone} role={toast.tone === "failed" ? "alert" : "status"}>
      <span className="studio-toast-icon" aria-hidden="true"><Glyph name={ICON[toast.tone]} size={16} /></span>
      <div className="studio-toast-body">
        <p className="studio-toast-title">{toast.tone === "failed" ? `${toast.title} failed` : toast.title}</p>
        {toast.detail ? <p className="studio-toast-detail">{toast.detail}</p> : null}
      </div>
      <div className="studio-toast-actions">
        {toast.action ? (
          <button type="button" className="studio-button" onClick={() => { toast.action?.run(); queue.dismiss(toast.id); }}>{toast.action.label}</button>
        ) : null}
        <button type="button" className="studio-button studio-button-ghost studio-toast-close" aria-label={`Dismiss: ${toast.title}`} data-hint="Dismiss this notification" onClick={() => queue.dismiss(toast.id)}>
          <Glyph name="close" size={14} />
        </button>
      </div>
    </li>
  );
}

/**
 * The toast region, bottom right above the hint bar. Newest last; at most three at once with a count of the rest. Timers pause while
 * the pointer or focus is inside, so nothing goes while it is being read.
 */
export function Toasts({ queue }: { readonly queue: ToastQueue }) {
  const items = useSyncExternalStore(queue.subscribe, queue.list, queue.list);
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const shown = items.slice(0, TOAST_VISIBLE);
  const waiting = items.length - shown.length;
  return (
    <section
      className="studio-toasts"
      aria-label="Notifications"
      onPointerEnter={() => setHovered(true)}
      onPointerLeave={() => setHovered(false)}
      onFocus={() => setFocused(true)}
      onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setFocused(false); }}
    >
      <ol className="studio-toast-list">
        {shown.map((toast) => <ToastCard key={toast.id} toast={toast} queue={queue} paused={hovered || focused} />)}
      </ol>
      {waiting > 0 ? <p className="studio-toast-more">{waiting} more waiting</p> : null}
    </section>
  );
}
