import { useEffect, useState } from "react";
import { frames, type FrameScheduler, type FrameStats } from "../frame/scheduler";
import "./perfOverlay.css";

/** The frame loop's budget per frame (DESIGN.md, Canvas performance: Budget). */
export const FRAME_BUDGET_MS = 4;
/** How often the overlay reads the numbers; it never draws on the frame loop it measures. */
const REFRESH_MS = 500;
/** The window long tasks are summed over. */
const LONG_TASK_WINDOW_MS = 5000;

/** Whether the overlay is on: `?perf` in the address, or `mint-studio.perf` set to 1 in local storage (a Tauri dev build's devtools). */
export function perfOverlayWanted(location: Pick<Location, "search">, storage: Pick<Storage, "getItem"> | null): boolean {
  return new URLSearchParams(location.search).has("perf") || storage?.getItem("mint-studio.perf") === "1";
}

interface LongTasks {
  readonly count: number;
  readonly total: number;
}

/** Main-thread tasks over 50 ms in the last five seconds, where the platform reports them (Chromium and WebView2; not WebKit). */
function useLongTasks(): LongTasks | null {
  const [tasks, setTasks] = useState<LongTasks | null>(null);
  useEffect(() => {
    if (typeof PerformanceObserver === "undefined" || !PerformanceObserver.supportedEntryTypes?.includes("longtask")) return;
    let seen: { readonly at: number; readonly duration: number }[] = [];
    const observer = new PerformanceObserver((list) => {
      seen = [...seen, ...list.getEntries().map((entry) => ({ at: entry.startTime + entry.duration, duration: entry.duration }))];
    });
    observer.observe({ type: "longtask" });
    const timer = setInterval(() => {
      const since = performance.now() - LONG_TASK_WINDOW_MS;
      seen = seen.filter((task) => task.at >= since);
      setTasks({ count: seen.length, total: seen.reduce((sum, task) => sum + task.duration, 0) });
    }, REFRESH_MS);
    return () => {
      observer.disconnect();
      clearInterval(timer);
    };
  }, []);
  return tasks;
}

const ms = (value: number) => `${value.toFixed(1)} ms`;

/**
 * The dev performance overlay (DESIGN.md, Canvas performance): the frame loop's own work per frame against its 4 ms budget, the frame
 * rate and late frames, long tasks and the registered draws. Corner of the window, above the hint bar; it takes no pointer and is never
 * announced. Its numbers are also on its `data-*` attributes, for a scripted frame-time check.
 */
export function PerfOverlay({ scheduler = frames }: { readonly scheduler?: FrameScheduler }) {
  const [stats, setStats] = useState<FrameStats>(() => scheduler.stats());
  const tasks = useLongTasks();
  useEffect(() => {
    const timer = setInterval(() => setStats(scheduler.stats()), REFRESH_MS);
    return () => clearInterval(timer);
  }, [scheduler]);

  const over = stats.work.p95 > FRAME_BUDGET_MS;
  const fps = stats.interval.p50 > 0 ? Math.round(1000 / stats.interval.p50) : 0;
  return (
    <aside
      className="perf-overlay" aria-label="Performance" aria-live="off" data-over={over || undefined}
      data-work-p50={stats.work.p50.toFixed(2)} data-work-p95={stats.work.p95.toFixed(2)} data-work-max={stats.work.max.toFixed(2)}
      data-late={stats.late} data-frames={stats.frames} data-long-tasks={tasks?.count ?? ""} data-long-task-ms={tasks ? Math.round(tasks.total) : ""}
    >
      <dl>
        <dt>Frame loop</dt>
        <dd>
          <span className="perf-value">{ms(stats.work.p50)}</span> median · <span className="perf-value">{ms(stats.work.p95)}</span> p95 · {ms(stats.work.max)} max
          <span className="perf-verdict">{over ? `Over the ${FRAME_BUDGET_MS} ms budget` : `Within ${FRAME_BUDGET_MS} ms`}</span>
        </dd>
        <dt>Frames</dt>
        <dd><span className="perf-value">{fps} fps</span> · {ms(stats.interval.p95)} p95 · {stats.late} of {stats.frames} late</dd>
        <dt>Long tasks</dt>
        <dd>{tasks ? `${tasks.count} in 5 s · ${Math.round(tasks.total)} ms` : "Not reported here"}</dd>
        <dt>Draws</dt>
        <dd>{stats.draws}</dd>
      </dl>
    </aside>
  );
}
