import type { Theme } from "@mint-studio/theme";
import { useMemo, useRef, useState, type DragEvent } from "react";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore } from "../../services";
import type { ThemeEntry } from "../../theme/themeController";
import { contrastIssues, issueSummary, type ContrastIssue } from "./themeChecks";
import { ThemePreview, ThemeScope } from "./ThemePreview";

const RULE_TEXT: Readonly<Record<ContrastIssue["rule"], string>> = {
  text: "Hard to read",
  booth: "Too faint for the Booth",
  stem: "Stem colour too faint",
};

function Swatches({ theme, reducedMotion }: { theme: Theme; reducedMotion: boolean }) {
  return (
    <ThemeScope theme={theme} reducedMotion={reducedMotion} className="theme-swatches">
      <span className="theme-swatch-bg"><span className="theme-swatch-accent" /><span className="theme-swatch-text">Aa</span></span>
      <span className="theme-swatch-stem" data-stem="voice" />
      <span className="theme-swatch-stem" data-stem="drums" />
      <span className="theme-swatch-stem" data-stem="bass" />
      <span className="theme-swatch-stem" data-stem="rest" />
    </ThemeScope>
  );
}

function ThemeCard({ entry, active, reducedMotion, onPreview, onSelect, onRemove }: {
  entry: ThemeEntry; active: boolean; reducedMotion: boolean;
  onPreview: (name: string | null) => void; onSelect: (name: string) => void; onRemove: (name: string) => void;
}) {
  const { theme, builtin } = entry;
  const issues = useMemo(() => contrastIssues(theme), [theme]);
  const hard = issues.some((issue) => issue.rule === "text");
  return (
    <li className="theme-card" data-active={active || undefined} onPointerEnter={() => onPreview(theme.name)}>
      <label className="theme-choice">
        <input type="radio" name="theme" className="visually-hidden" checked={active} onChange={() => onSelect(theme.name)} onFocus={() => onPreview(theme.name)} />
        <Swatches theme={theme} reducedMotion={reducedMotion} />
        <span className="theme-card-text">
          <span className="theme-name">{theme.name}</span>
          <span className="theme-meta">
            <span className="theme-origin">{builtin ? "Built in" : "Installed"}</span>
            <span className="theme-check" data-tone={issues.length === 0 ? "ok" : hard ? "danger" : "warn"}>
              <span aria-hidden="true">{issues.length === 0 ? "✓ " : "⚠ "}</span>{issueSummary(issues)}
            </span>
          </span>
        </span>
        {active ? <span className="theme-active-mark"><span aria-hidden="true">● </span>In use</span> : null}
      </label>
      {builtin ? null : (
        <button type="button" className="studio-button studio-button-ghost theme-remove" aria-label={`Remove ${theme.name}`} onClick={() => onRemove(theme.name)}>Remove</button>
      )}
    </li>
  );
}

function ContrastReport({ theme }: { theme: Theme }) {
  const issues = useMemo(() => contrastIssues(theme), [theme]);
  if (issues.length === 0) {
    return <p className="theme-report" data-tone="ok"><span aria-hidden="true">✓ </span>Every required pair reads at 4.5:1, Booth&apos;s critical pairs at 7:1 and every stem colour at 3:1.</p>;
  }
  return (
    <div className="theme-report" data-tone={issues.some((issue) => issue.rule === "text") ? "danger" : "warn"} role="status">
      <p className="theme-report-title"><span aria-hidden="true">⚠ </span>{theme.name} loads, but some colours are hard to tell apart:</p>
      <ul className="theme-issues">
        {issues.map((issue) => (
          <li key={`${issue.rule}-${issue.foreground}-${issue.background}`} className="theme-issue">
            <span className="theme-issue-rule">{RULE_TEXT[issue.rule]}</span>
            <span className="theme-issue-pair">{issue.foreground} on {issue.background}</span>
            <span className="theme-issue-ratio">{issue.ratio.toFixed(2)}:1 <span className="theme-issue-needed">needs {issue.needed}:1</span></span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Theme (Studio sheet): pick a theme with a live preview, see its contrast checks, import a theme file, remove installed ones. */
export function ThemePanel() {
  const { theme: controller } = useServices();
  const state = useStore(controller.state, (value) => value);
  const input = useRef<HTMLInputElement>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [previewName, setPreviewName] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);
  const active = state.entries.find((entry) => entry.theme.name === state.active)?.theme ?? controller.active;
  const previewed = state.entries.find((entry) => entry.theme.name === previewName)?.theme ?? active;

  const importFile = async (file: File | undefined) => {
    if (!file) return;
    const reason = await controller.install(await file.text());
    setProblem(reason ? `${file.name}: ${reason}` : null);
    if (input.current) input.current.value = "";
  };
  const onDrop = (event: DragEvent) => {
    event.preventDefault();
    setDragging(false);
    void importFile(event.dataTransfer.files[0]);
  };

  return (
    <PanelBody label="Theme" className="themes">
      <div className="theme-layout">
        <fieldset className="theme-picker" onPointerLeave={() => setPreviewName(null)} onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setPreviewName(null); }}>
          <legend className="theme-heading">Themes</legend>
          <ul className="theme-cards">
            {state.entries.map((entry) => (
              <ThemeCard
                key={entry.theme.name} entry={entry} active={state.active === entry.theme.name} reducedMotion={state.reducedMotion}
                onPreview={setPreviewName} onSelect={(name) => { setPreviewName(null); controller.select(name); }} onRemove={(name) => void controller.uninstall(name)}
              />
            ))}
          </ul>
        </fieldset>
        <section className="theme-preview-box" aria-labelledby="theme-preview-heading">
          <h3 className="theme-heading" id="theme-preview-heading">
            {previewed.name === active.name ? `Preview · ${active.name}` : `Preview · ${previewed.name}`}
            {previewed.name === active.name ? null : <span className="theme-preview-note"> (not applied: choose it to use it)</span>}
          </h3>
          <ThemePreview theme={previewed} reducedMotion={state.reducedMotion} />
          <ContrastReport theme={previewed} />
        </section>
      </div>
      {state.notes.length > 0 ? (
        <ul className="theme-notes" aria-label="Theme loading notes">
          {state.notes.map((note) => <li key={note}><span aria-hidden="true">ⓘ </span>{note}</li>)}
        </ul>
      ) : null}
      <div
        className="theme-import" data-dragging={dragging || undefined}
        onDragOver={(event) => { event.preventDefault(); setDragging(true); }} onDragLeave={() => setDragging(false)} onDrop={onDrop}
      >
        <span className="theme-import-text">Drop a theme file (.json) here, or</span>
        <button type="button" className="studio-button" onClick={() => input.current?.click()}>Import theme…</button>
        <input ref={input} type="file" accept="application/json,.json" className="visually-hidden" tabIndex={-1} aria-label="Theme file" onChange={(event) => void importFile(event.target.files?.[0])} />
      </div>
      <p className="theme-problem" role={problem ? "alert" : undefined}>{problem ? <><span aria-hidden="true">⚠ </span>Not imported. {problem}</> : ""}</p>
    </PanelBody>
  );
}
