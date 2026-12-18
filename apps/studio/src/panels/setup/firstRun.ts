import { useEffect } from "react";
import { useServices } from "../../services";
import type { StudioState } from "../../state/studio";
import { noStemModel, setupFlowFor, type SetupFlowState } from "./flow";

/**
 * Whether first run should open Setup (DESIGN.md, Setup): the DJ has not dismissed it, and either the engine plays through no device
 * (`mode: "none"`) or no stem model is installed. Undecided (null) until the engine reported its output and the stem status loaded.
 */
export function firstRunNeedsSetup(flow: SetupFlowState, studio: Pick<StudioState, "output">): boolean | null {
  if (!flow.loaded) return null;
  if (flow.progress.dismissed) return false;
  const status = flow.provision.status;
  if (status.kind === "pending" || studio.output === null) return null;
  const noOutput = studio.output.mode === "none";
  return noOutput || (status.kind === "ready" && noStemModel(status.value)) || status.kind === "failed";
}

/**
 * Opens Setup once at start when `firstRunNeedsSetup` says so, through `view.panel.open` (so it opens only where Setup may: in Studio,
 * as a sheet; never in Booth). The workspace calls this once.
 */
export function useFirstRunSetup(): void {
  const services = useServices();
  useEffect(() => {
    const flow = setupFlowFor(services);
    let decided = false;
    const check = () => {
      if (decided) return;
      const needs = firstRunNeedsSetup(flow.state.get(), services.studio.state.get());
      if (needs === null) return;
      decided = true;
      stops.forEach((stop) => stop());
      if (needs) void services.commands.run("view.panel.open", { panel: "setup" });
    };
    const stops = [flow.state.subscribe(check), services.studio.state.subscribe(check)];
    check();
    return () => stops.forEach((stop) => stop());
  }, [services]);
}
