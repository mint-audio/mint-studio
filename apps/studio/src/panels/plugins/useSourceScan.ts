import { useCallback, useEffect, useState } from "react";
import type { JobCounts, Uid } from "../../bridge/library";
import { useServices } from "../../services";

/** A source's library scan as `library.job` reports it (docs/library.md, Scan), or why starting one was refused. */
export type ScanState =
  | { readonly state: "idle" }
  | { readonly state: "starting"; readonly full: boolean }
  | { readonly state: "running"; readonly job: Uid; readonly done: number; readonly total: number | null; readonly counts: JobCounts | null }
  | { readonly state: "done"; readonly counts: JobCounts | null; readonly at: number }
  | { readonly state: "cancelled" }
  | { readonly state: "failed"; readonly code: string; readonly message: string };

export interface SourceScan {
  readonly scan: ScanState;
  start(full: boolean): void;
  cancel(): void;
}

/** Follows every scan of one source (started here, at app start, or by a script) and starts or cancels one. */
export function useSourceScan(pluginId: string): SourceScan {
  const { library, commands } = useServices();
  const [scan, setScan] = useState<ScanState>({ state: "idle" });

  useEffect(() => library.subscribe((event) => {
    if (event.type !== "library.job" || event.kind !== "scan" || event.source !== pluginId) return;
    switch (event.state) {
      case "running":
        setScan({ state: "running", job: event.job, done: event.done, total: event.total, counts: event.counts ?? null });
        return;
      case "done":
        setScan({ state: "done", counts: event.counts ?? null, at: Date.now() });
        return;
      case "cancelled":
        setScan({ state: "cancelled" });
        return;
      case "failed":
        setScan({ state: "failed", code: event.error?.code ?? "io_failed", message: event.error?.message ?? "The scan stopped." });
    }
  }), [library, pluginId]);

  const start = useCallback((full: boolean) => {
    setScan({ state: "starting", full });
    void commands.run("library.scan", { plugin_id: pluginId, ...(full ? { full: true } : {}) }).then((answer) => {
      if (answer.ok) {
        const job = (answer.result as { readonly job?: Uid } | null)?.job;
        setScan((now) => (now.state === "starting" && job ? { state: "running", job, done: 0, total: null, counts: null } : now));
      } else {
        setScan({ state: "failed", code: answer.error.domain_code ?? answer.error.code, message: answer.error.message });
      }
    });
  }, [commands, pluginId]);

  const cancel = useCallback(() => {
    if (scan.state !== "running") return;
    library.jobCancel(scan.job).catch((error: unknown) => setScan({ state: "failed", code: "cancel", message: error instanceof Error ? error.message : String(error) }));
  }, [library, scan]);

  return { scan, start, cancel };
}
