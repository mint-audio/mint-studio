import { stemColors, type Theme } from "@mint-studio/theme";
import { useRef, useState } from "react";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore } from "../../services";

function Swatches({ theme }: { theme: Theme }) {
  const stems = stemColors(theme);
  const colors = [theme.colors.bg, theme.colors.surface, theme.colors.accent, stems.voice, stems.drums, stems.bass, stems.rest];
  return (
    <span className="swatches" aria-hidden="true">
      {colors.map((color, at) => <span key={at} className="swatch" style={{ background: color }} />)}
    </span>
  );
}

export function ThemePanel() {
  const { theme: controller } = useServices();
  const state = useStore(controller.state, (value) => value);
  const input = useRef<HTMLInputElement>(null);
  const [problem, setProblem] = useState<string | null>(null);

  const importFile = async (file: File | undefined) => {
    if (!file) return;
    setProblem(await controller.install(await file.text()));
    if (input.current) input.current.value = "";
  };

  return (
    <PanelBody label="Theme" className="themes">
      <fieldset className="theme-list">
        <legend>Theme</legend>
        {state.entries.map(({ theme, builtin }) => (
          <div key={theme.name} className="theme-row">
            <label className="theme-choice">
              <input type="radio" name="theme" checked={state.active === theme.name} onChange={() => controller.select(theme.name)} />
              <span className="theme-name">{theme.name}</span>
              <Swatches theme={theme} />
            </label>
            {builtin ? <span className="studio-badge">Built in</span> : <button type="button" className="studio-button studio-button-danger" aria-label={`Remove ${theme.name}`} onClick={() => void controller.uninstall(theme.name)}>Remove</button>}
          </div>
        ))}
      </fieldset>
      {state.warnings.length > 0 ? (
        <div className="theme-warnings" role="status">
          <p>This theme is hard to read in places (needs 4.5:1):</p>
          <ul>{state.warnings.map((warning) => <li key={`${warning.foreground}-${warning.background}`}>{warning.foreground} on {warning.background}: {warning.ratio.toFixed(2)}:1</li>)}</ul>
        </div>
      ) : null}
      {state.notes.length > 0 ? <ul className="theme-notes" aria-label="Theme loading notes">{state.notes.map((note, at) => <li key={at}>{note}</li>)}</ul> : null}
      <div className="theme-import">
        <label className="studio-button">
          Import theme…
          <input ref={input} type="file" accept="application/json,.json" className="visually-hidden" onChange={(event) => void importFile(event.target.files?.[0])} />
        </label>
        {problem ? <p className="inline-error" role="alert">{problem}</p> : null}
      </div>
    </PanelBody>
  );
}
