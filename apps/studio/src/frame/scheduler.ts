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
  /** A monotonic clock in milliseconds, for timing the loop's work. */
  readonly clock?: () => number;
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
  clock: () => performance.now(),
  ...(typeof IntersectionObserver === "undefined" ? {} : {
    observe: (callback) => {
      const observer = new IntersectionObserver((entries) => callback(entries.map((entry) => ({ target: entry.target, visible: entry.isIntersecting }))));
      return { observe: (element) => observer.observe(element), unobserve: (element) => observer.unobserve(element) };
    },
  }),
});

/** How long the loop keeps running after the last `wake()` (a state change, an input), so decays, fades and drags finish drawing. */
export const LINGER_MS = 1500;

/** How many recent frames the loop's timing covers (about 4 s at 60 Hz). */
export const FRAME_WINDOW = 240;

/** The frame loop's own cost over its recent frames (DESIGN.md, Canvas performance: Budget), for the dev performance overlay. */
export interface FrameStats {
  /** Frames timed (up to `FRAME_WINDOW`). */
  readonly frames: number;
  /** Milliseconds of draw work per frame: median, 95th percentile and worst. */
  readonly work: { readonly p50: number; readonly p95: number; readonly max: number };
  /** Milliseconds between frames: median and 95th percentile. */
  readonly interval: { readonly p50: number; readonly p95: number };
  /** Frames that came more than 25 ms after the previous one. */
  readonly late: number;
  /** Draw callbacks registered now. */
  readonly draws: number;
}

const percentile = (sorted: readonly number[], at: number): number => sorted[Math.min(sorted.length - 1, Math.floor(at * sorted.length))] ?? 0;

/**
 * The one frame loop (DESIGN.md, Canvas performance): every animated readout and canvas draws from a single `requestAnimationFrame`, and
 * nothing draws while the page is hidden or its element is off screen (a background tab of the dock, a panel scrolled away, the other
 * workspace). The loop runs only while something moves: while `moving()` says so (a deck or pad playing, a clock counting), and for
 * `LINGER_MS` after each `wake()` (every state change and input). Otherwise it stops, so an idle window uses no frame time.
 */
export class FrameScheduler {
  private readonly entries = new Set<Entry>();
  private readonly byElement = new Map<Element, Set<Entry>>();
  private readonly watcher: ReturnType<NonNullable<FrameHost["observe"]>> | null;
  private frame: number | null = null;
  /** Ring buffers of the last `FRAME_WINDOW` frames: work per frame and the gap since the previous frame (NaN after an idle loop). */
  private readonly work = new Float64Array(FRAME_WINDOW);
  private readonly gaps = new Float64Array(FRAME_WINDOW);
  private timed = 0;
  private last: number | null = null;
  /** Whether something animates on its own, without state changes waking the loop. */
  private moving: () => boolean = () => false;
  /** A wake since the last frame: the next frame starts a new linger. */
  private woken = true;
  /** The frame time until which the loop runs without anything moving. */
  private awakeUntil = 0;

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
    this.wake();
    return () => this.remove(entry);
  }

  /** Keeps the loop running for `LINGER_MS` from the next frame. */
  wake(): void {
    this.woken = true;
    this.schedule();
  }

  /** Sets what keeps the loop running with no state change (playback interpolates between the engine's events). */
  keepRunningWhile(moving: () => boolean): void {
    this.moving = moving;
    this.schedule();
  }

  /** Whether a frame is requested (for tests and diagnostics). */
  get running(): boolean {
    return this.frame !== null;
  }

  /** How many draws are registered (for tests and diagnostics). */
  get size(): number {
    return this.entries.size;
  }

  /** The loop's timing over its recent frames; zeros before the first frame or without a clock. */
  stats(): FrameStats {
    const count = Math.min(this.timed, FRAME_WINDOW);
    const work = [...this.work.subarray(0, count)].sort((a, b) => a - b);
    const gaps = [...this.gaps.subarray(0, count)].filter((gap) => !Number.isNaN(gap)).sort((a, b) => a - b);
    return {
      frames: count,
      work: { p50: percentile(work, 0.5), p95: percentile(work, 0.95), max: work[work.length - 1] ?? 0 },
      interval: { p50: percentile(gaps, 0.5), p95: percentile(gaps, 0.95) },
      late: gaps.filter((gap) => gap > 25).length,
      draws: this.entries.size,
    };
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
      this.last = null;
    }
  }

  private schedule(): void {
    if (this.frame === null && this.entries.size > 0) this.frame = this.host.request((now) => this.tick(now));
  }

  private tick(now: number): void {
    this.frame = null;
    if (this.woken) {
      this.woken = false;
      this.awakeUntil = now + LINGER_MS;
    }
    if (!this.host.hidden()) {
      const start = this.host.clock?.();
      for (const entry of [...this.entries]) {
        if (entry.visible && (!entry.element || entry.element.isConnected)) entry.draw(now);
      }
      if (start !== undefined) this.time(now, this.host.clock!() - start);
    } else this.last = null;
    if (now < this.awakeUntil || this.moving()) this.schedule();
    else this.last = null;
  }

  private time(now: number, work: number): void {
    const at = this.timed % FRAME_WINDOW;
    this.work[at] = work;
    this.gaps[at] = this.last === null ? Number.NaN : now - this.last;
    this.last = now;
    this.timed += 1;
  }
}

export const frames = new FrameScheduler();
