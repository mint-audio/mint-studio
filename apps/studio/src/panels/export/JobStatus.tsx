import { StateBlock } from "@mint-studio/ui";
import { useState } from "react";
import type { LibraryJobKind } from "../../bridge/library";
import { useStore } from "../../services";
import type { JobTracker } from "./jobs";
import { LIBRARY_ERROR_HINT } from "./labels";

/**
 * A job's pending and failed states: a determinate bar with a label and Cancel while it runs, the library's code by name when it fails.
 * `unit` names what is counted ("tracks"). Codes in `inline` are shown by the caller on the control they concern instead.
 */
export function JobStatus<K extends LibraryJobKind>({ tracker, verb, unit, inline = [] }: { tracker: JobTracker<K>; verb: string; unit: string; inline?: readonly string[] }) {
  const view = useStore(tracker.view, (state) => state);
  const [cancelProblem, setCancelProblem] = useState<string | null>(null);
  if (view.phase === "starting") return <StateBlock kind="pending" title={`${verb}…`} detail="Checking the choices with the library." />;
  if (view.phase === "running") {
    const progress = view.total ? (100 * view.done) / view.total : undefined;
    return (
      <StateBlock kind="pending" title={verb} progress={progress} detail={view.total ? `${view.done} of ${view.total} ${unit}` : `${view.done} ${unit} so far`}>
        <button type="button" className="studio-button" onClick={() => {
          setCancelProblem(null);
          tracker.cancel().catch((error: unknown) => setCancelProblem(error instanceof Error ? error.message : String(error)));
        }}>Cancel</button>
        {cancelProblem ? <span className="inline-error" role="alert">Cancel failed: {cancelProblem}</span> : null}
      </StateBlock>
    );
  }
  if (view.phase === "failed" && !inline.includes(view.code)) {
    return (
      <StateBlock kind="failed" title={`Library: ${view.code}`} detail={`${view.message} ${LIBRARY_ERROR_HINT[view.code] ?? ""}`.trim()}>
        <button type="button" className="studio-button" onClick={() => tracker.reset()}>Dismiss</button>
      </StateBlock>
    );
  }
  return null;
}
