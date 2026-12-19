import { useCallback, useEffect, useState } from "react";
import type { JobCounts, LibraryJobEvent, Uid } from "../../bridge/library";
import { useServices, useStore } from "../../services";
import { setupFlowFor } from "../setup/flow";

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

/** What one `library.job` scan event says, arrived at `at`. */
export function scanFromEvent(event: LibraryJobEvent, at: number): ScanState {
  switch (event.state) {
    case "running": return { state: "running", job: event.job, done: event.done, total: event.total, counts: event.counts ?? null };
    case "done": return { state: "done", counts: event.counts ?? null, at };
    case "cancelled": return { state: "cancelled" };
    case "failed": return { state: "failed", code: event.error?.code ?? "io_failed", message: event.error?.message ?? "The scan stopped." };
  }
}

/**
 * Follows every scan of one source and starts or cancels one. Scans that ran before the sheet opened (the start-up scan, Setup, Settings,
 * a script) come from the window's Setup flow, which hears every scan since the app started.
 */
export function useSourceScan(pluginId: string): SourceScan {
  const services = useServices();
  const { library, commands } = services;
  const recorded = useStore(setupFlowFor(services).state, (state) => state.scans[pluginId] ?? null);
  const [own, setScan] = useState<ScanState>({ state: "idle" });
  const scan = own.state === "idle" && recorded ? scanFromEvent(recorded.event, recorded.at) : own;

  useEffect(() => library.subscribe((event) => {
    if (event.type !== "library.job" || event.kind !== "scan" || event.source !== pluginId) return;
    setScan(scanFromEvent(event, Date.now()));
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
