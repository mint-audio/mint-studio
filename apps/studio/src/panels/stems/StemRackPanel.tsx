import { useServices, useStudio } from "../../services";
import { PanelBody } from "../../components/PanelBody";
import { useLaneDecks } from "../../workspace/useProfile";
import { DeckRack } from "./DeckRack";
import { PROVIDER_LABEL, activeAccelerator, splitBlock } from "./rackModel";
import { useStemEnvironment, type StemEnvironment } from "./useStemEnvironment";

/** The rack's top line: the stem model and the accelerator splits run on, each with its own pending, unavailable and failed look. */
function Environment({ environment }: { environment: StemEnvironment }) {
  const { commands } = useServices();
  const { accelerators, status, error, retry } = environment;
  if (error) {
    return (
      <div className="rack-env" data-tone="danger" role="alert">
        <span className="rack-env-icon" aria-hidden="true">⚠</span>
        <span className="rack-env-text">Stem setup could not be read. {error}</span>
        <button type="button" className="studio-button" onClick={retry}>Retry</button>
      </div>
    );
  }
  if (accelerators === null || status === null) {
    return (
      <div className="rack-env" role="status" aria-label="Reading stem setup">
        <span className="studio-skeleton studio-skeleton-line rack-env-skeleton" aria-hidden="true" />
      </div>
    );
  }
  const model = status.models.find((one) => one.state === "installed") ?? null;
  const accelerator = activeAccelerator(accelerators);
  const block = splitBlock(accelerators, status);
  return (
    <div className="rack-env" data-tone={block ? "muted" : undefined}>
      <span className="rack-env-item">
        <span className="rack-env-label">Model</span>
        <span className="rack-env-value">{model ? model.name : "Not installed"}</span>
      </span>
      <span className="rack-env-item">
        <span className="rack-env-label">Accelerator</span>
        <span className="rack-env-value">{accelerator ? `${PROVIDER_LABEL[accelerator.provider]}${accelerator.state === "active" ? "" : " (available)"}` : "None"}</span>
      </span>
      {block ? (
        <>
          <span className="rack-env-text">{block}</span>
          <button type="button" className="studio-button" onClick={() => void commands.run("view.panel.open", { panel: "setup" })}>Open Setup</button>
        </>
      ) : null}
    </div>
  );
}

/** Stem rack (Studio): each visible deck's four stems with level, kill, solo and effect routing (DESIGN.md, Stem rack). */
export function StemRackPanel() {
  const environment = useStemEnvironment();
  const decks = useLaneDecks();
  const connected = useStudio((state) => state.connection === "connected");
  const block = splitBlock(environment.accelerators, environment.status);
  return (
    <PanelBody label="Stem rack" className="rack">
      <Environment environment={environment} />
      <div className="rack-decks" data-decks={decks.length} data-connected={connected || undefined}>
        {decks.map((deck) => <DeckRack key={deck} deck={deck} block={block} />)}
      </div>
    </PanelBody>
  );
}
