export type FrameDraw = (now: number) => void;

export interface FrameJob {
  /** Draws while the element (when given) is on screen. */
  readonly draw: FrameDraw;
  readonly element: Element | null;
}

interface Entry extends FrameJob {
  visible: boolean;
}

export interface FrameHost {
  readonly request: (tick: (now: number) => void) => number;
  readonly cancel: (id: number) => void;
  /** Whether the page is hidden (a minimised window, another tab). */
  readonly hidden: () => boolean;
  /** Watches elements' visibility; absent where the platform has no IntersectionObserver (then every element counts as shown). */
  readonly observe?: (callback: (changes: readonly { readonly target: Element; readonly visible: boolean }[]) => void) => {
    observe(element: Element): void;
    unobserve(element: Element): void;
  };
}

const browserHost = (): FrameHost => ({
  request: (tick) => requestAnimationFrame(tick),
  cancel: (id) => cancelAnimationFrame(id),
  hidden: () => document.hidden,
  ...(typeof IntersectionObserver === "undefined" ? {} : {
    observe: (callback) => {
      const observer = new IntersectionObserver((entries) => callback(entries.map((entry) => ({ target: entry.target, visible: entry.isIntersecting }))));
      return { observe: (element) => observer.observe(element), unobserve: (element) => observer.unobserve(element) };
    },
  }),
});

/**
 * The one frame loop (DESIGN.md, Canvas performance): every animated readout and canvas draws from a single `requestAnimationFrame`, and
 * nothing draws while the page is hidden or its element is off screen (a background tab of the dock, a panel scrolled away, the other
 * workspace). The loop stops when nothing is registered.
 */
export class FrameScheduler {
  private readonly entries = new Set<Entry>();
  private readonly byElement = new Map<Element, Set<Entry>>();
  private readonly watcher: ReturnType<NonNullable<FrameHost["observe"]>> | null;
  private frame: number | null = null;

  constructor(private readonly host: FrameHost = browserHost()) {
    this.watcher = host.observe?.((changes) => {
      for (const { target, visible } of changes) for (const entry of this.byElement.get(target) ?? []) entry.visible = visible;
    }) ?? null;
  }

  /** Registers a draw; returns the unregister. */
  add(job: FrameJob): () => void {
    const entry: Entry = { ...job, visible: true };
    this.entries.add(entry);
    if (job.element && this.watcher) {
      const shared = this.byElement.get(job.element);
      if (shared) shared.add(entry);
      else {
        this.byElement.set(job.element, new Set([entry]));
        this.watcher.observe(job.element);
      }
    }
    this.schedule();
    return () => this.remove(entry);
  }

  /** How many draws are registered (for tests and diagnostics). */
  get size(): number {
    return this.entries.size;
  }

  private remove(entry: Entry): void {
    this.entries.delete(entry);
    if (entry.element) {
      const shared = this.byElement.get(entry.element);
      shared?.delete(entry);
      if (shared?.size === 0) {
        this.byElement.delete(entry.element);
        this.watcher?.unobserve(entry.element);
      }
    }
    if (this.entries.size === 0 && this.frame !== null) {
      this.host.cancel(this.frame);
      this.frame = null;
    }
  }

  private schedule(): void {
    if (this.frame === null && this.entries.size > 0) this.frame = this.host.request((now) => this.tick(now));
  }

  private tick(now: number): void {
    this.frame = null;
    if (!this.host.hidden()) {
      for (const entry of [...this.entries]) {
        if (entry.visible && (!entry.element || entry.element.isConnected)) entry.draw(now);
      }
    }
    this.schedule();
  }
}

export const frames = new FrameScheduler();
