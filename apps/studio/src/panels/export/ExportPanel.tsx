import { useRef, type KeyboardEvent } from "react";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore } from "../../services";
import { ClubExport } from "./ClubExport";
import { exportForm, type ExportTab } from "./exportForm";
import { RekordboxExchange } from "./RekordboxExchange";
import { Recordings } from "./Recordings";

const TABS: readonly { readonly id: ExportTab; readonly label: string }[] = [
  { id: "club", label: "Prepare for rekordbox" },
  { id: "rekordbox", label: "rekordbox XML" },
  { id: "recordings", label: "Recordings" },
];

/** The Export sheet (Studio): Prepare for rekordbox (club export), rekordbox XML exchange and the recordings of the mix (DESIGN.md, Export). */
export function ExportPanel() {
  const services = useServices();
  const form = exportForm(services);
  const tab = useStore(form, (state) => state.tab);
  const list = useRef<HTMLDivElement>(null);
  const select = (next: ExportTab, focus: boolean) => {
    form.update((state) => ({ ...state, tab: next }));
    if (focus) list.current?.querySelector<HTMLElement>(`#export-tab-${next}`)?.focus();
  };
  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const at = TABS.findIndex((one) => one.id === tab);
    const next = event.key === "ArrowRight" ? at + 1 : event.key === "ArrowLeft" ? at - 1 : event.key === "Home" ? 0 : event.key === "End" ? TABS.length - 1 : null;
    if (next === null) return;
    event.preventDefault();
    select(TABS[(next + TABS.length) % TABS.length]!.id, true);
  };

  return (
    <PanelBody label="Export" className="export">
      <div ref={list} className="export-tabs" role="tablist" aria-label="Export" onKeyDown={onKey}>
        {TABS.map((one) => (
          <button key={one.id} type="button" role="tab" id={`export-tab-${one.id}`} aria-controls={`export-panel-${one.id}`} aria-selected={tab === one.id}
            tabIndex={tab === one.id ? 0 : -1} className="export-tab" onClick={() => select(one.id, false)}>
            {one.label}
          </button>
        ))}
      </div>
      <div role="tabpanel" id={`export-panel-${tab}`} aria-labelledby={`export-tab-${tab}`} className="export-tabpanel">
        {tab === "club" ? <ClubExport /> : tab === "rekordbox" ? <RekordboxExchange /> : <Recordings />}
      </div>
    </PanelBody>
  );
}
