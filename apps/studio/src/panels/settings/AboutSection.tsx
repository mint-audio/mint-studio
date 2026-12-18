import { StateBlock } from "@mint-studio/ui";
import { useEffect, useState } from "react";
import { ENGINE_FEATURES } from "../../bridge/engine";
import { ErrorCode } from "../setup/ErrorCode";
import { failureCode } from "../setup/flow";
import { useServices, useStudio } from "../../services";

type Versions = { readonly kind: "pending" } | { readonly kind: "ready"; readonly value: Readonly<Record<string, unknown>> } | { readonly kind: "failed" | "unavailable"; readonly code: string; readonly message: string };

const CONNECTION: Readonly<Record<string, string>> = { connecting: "Connecting", connected: "Connected", disconnected: "Disconnected" };

/** About: versions (`app.version`), the bridges in use, the engine's features, and where settings are kept. */
export function AboutSection() {
  const { commands, engine, host, documents } = useServices();
  const connection = useStudio((state) => state.connection);
  const features = useStudio((state) => state.features);
  const [versions, setVersions] = useState<Versions>({ kind: "pending" });
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    let live = true;
    void commands.run("app.version").then((response) => {
      if (!live) return;
      if (response.ok) setVersions({ kind: "ready", value: (response.result ?? {}) as Record<string, unknown> });
      else setVersions({ kind: failureCode(response.error) === "no_app" || failureCode(response.error) === "unknown_command" ? "unavailable" : "failed", code: failureCode(response.error), message: response.error.message });
    });
    return () => { live = false; };
  }, [commands, asked]);
  return (
    <div className="settings-stack">
      <div className="settings-about-head">
        <span className="settings-about-mark" aria-hidden="true" />
        <div>
          <p className="settings-about-name">Mint Studio</p>
          <p className="settings-help">Stems, decks and pads, prepared in Studio and played in Booth.</p>
        </div>
      </div>
      <h4 className="settings-subhead">Versions</h4>
      {versions.kind === "pending" ? <StateBlock kind="pending" title="Asking the app for its versions" /> : null}
      {versions.kind === "unavailable" ? <StateBlock kind="unavailable" title="Versions come from the desktop app" detail={`This window has no app behind it (${versions.code}).`} /> : null}
      {versions.kind === "failed" ? (
        <StateBlock kind="failed" title="App: versions could not be read" detail={versions.message}>
          <button type="button" className="studio-button" onClick={() => { setVersions({ kind: "pending" }); setAsked((n) => n + 1); }}>Retry</button>
          <ErrorCode code={versions.code} />
        </StateBlock>
      ) : null}
      {versions.kind === "ready" ? (
        <dl className="settings-facts">
          {Object.entries(versions.value).map(([key, value]) => (
            <div key={key}><dt>{key.replace(/_/g, " ")}</dt><dd className="settings-num">{typeof value === "object" ? JSON.stringify(value) : String(value)}</dd></div>
          ))}
        </dl>
      ) : null}
      <h4 className="settings-subhead">Connections</h4>
      <dl className="settings-facts">
        <div><dt>Engine</dt><dd>{engine.label} · {CONNECTION[connection] ?? connection}</dd></div>
        <div><dt>Engine features</dt><dd>{features.length === 0 ? "None reported (an older engine)" : `${features.length} of ${ENGINE_FEATURES.length}`}</dd></div>
        <div><dt>Plugin host</dt><dd>{host.label}</dd></div>
        <div><dt>Settings kept in</dt><dd>{documents.label}</dd></div>
      </dl>
      {features.length > 0 && features.length < ENGINE_FEATURES.length ? (
        <p className="settings-line settings-dim">Not supported by this engine: {ENGINE_FEATURES.filter((one) => !features.includes(one)).join(", ").replace(/_/g, " ")}.</p>
      ) : null}
      <div className="settings-actions">
        <button type="button" className="studio-button" onClick={() => void commands.run("view.help")}>Shortcuts and commands</button>
      </div>
    </div>
  );
}
