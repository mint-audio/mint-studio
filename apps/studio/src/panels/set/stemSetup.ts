import { useServices, useStore } from "../../services";
import { setupFlowFor } from "../setup/flow";

/** Whether a stem split can run at all, and the way to make it possible: Setup opened on its Stems step. */
export interface StemSetup {
  /** No stem model is installed (known from the provisioning status; false while it is still being read), so every split would fail. */
  readonly missing: boolean;
  /** Opens Setup on its Stems step. */
  open(): void;
}

/**
 * The stem model's install state from the window's Setup flow, so the Set panel and the pad grid's capture say "No stem model installed"
 * and offer "Set up stems" instead of a split that ends in `model_missing`.
 */
export function useStemSetup(): StemSetup {
  const services = useServices();
  const flow = setupFlowFor(services);
  const missing = useStore(flow.state, (state) => state.provision.status.kind === "ready" && !state.provision.status.value.models.some((model) => model.state === "installed"));
  return {
    missing,
    open: () => {
      flow.reopen();
      flow.go("stems");
      void services.commands.run("view.panel.open", { panel: "setup" });
    },
  };
}
