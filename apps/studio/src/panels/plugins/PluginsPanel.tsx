import { Skeleton, StateBlock } from "@mint-studio/ui";
import { useState } from "react";
import type { Lifecycle, PluginInfo } from "../../bridge/host";
import { PanelBody } from "../../components/PanelBody";
import { useServices } from "../../services";
import { Account, Capabilities, Folders, Permissions, ScanSection, Settings, sharesFolders, type RunAction } from "./PluginSections";
import { LIFECYCLE_ICON, LIFECYCLE_TEXT, NOT_CONSUMED, OFF, POINT_NOUN, POINT_ORDER, POINT_TITLE } from "./pluginText";
import { usePluginList } from "./usePluginList";

const tone = (lifecycle: Lifecycle) =>
  lifecycle === "ready" ? "accent" : lifecycle === "failed" ? "danger" : lifecycle === "degraded" ? "warn" : lifecycle === "starting" || lifecycle === "enabled" ? "busy" : "muted";

function PluginCard({ plugin, run }: { plugin: PluginInfo; run: RunAction }) {
  const { host } = useServices();
  const off = OFF.includes(plugin.lifecycle);
  const point = plugin.extensionPoints[0];
  const isSource = plugin.extensionPoints.includes("source");
  // A plugin whose every extension point the app does not consume yet says so, instead of promising what enabling it gives.
  const unused = plugin.extensionPoints.length > 0 && plugin.extensionPoints.every((one) => NOT_CONSUMED[one]) ? NOT_CONSUMED[plugin.extensionPoints[0]!]! : null;
  return (
    <li className="plugin" data-lifecycle={plugin.lifecycle} aria-labelledby={`plugin-${plugin.id}`}>
      <header className="plugin-head">
        <div className="plugin-ident">
          <h4 className="plugin-name" id={`plugin-${plugin.id}`}>{plugin.name} <span className="plugin-version">{plugin.version}</span></h4>
          <p className="plugin-desc">{plugin.description}</p>
        </div>
        <span className="plugin-state" data-tone={tone(plugin.lifecycle)}>
          <span aria-hidden="true">{LIFECYCLE_ICON[plugin.lifecycle]} </span>{LIFECYCLE_TEXT[plugin.lifecycle]}
        </span>
        <div className="plugin-actions">
          {plugin.lifecycle === "failed" ? (
            <button type="button" className="studio-button plugin-small" aria-label={`Retry ${plugin.name}`} onClick={() => void run(plugin.name, () => host.retryPlugin(plugin.id))}>Retry</button>
          ) : null}
          <button
            type="button" className={`studio-button plugin-small${off ? "" : " studio-button-ghost"}`} aria-label={`${off ? "Enable" : "Disable"} ${plugin.name}`}
            disabled={plugin.lifecycle === "starting"} onClick={() => void run(plugin.name, () => host.setPluginEnabled(plugin.id, off))}
          >
            {off ? "Enable" : "Disable"}
          </button>
        </div>
      </header>
      {plugin.statusMessage ? (
        <p className="plugin-status" data-tone={tone(plugin.lifecycle)} role={plugin.lifecycle === "failed" ? "alert" : undefined}>
          {plugin.lifecycle === "failed" ? <span aria-hidden="true">⚠ </span> : null}{plugin.statusMessage}{plugin.lifecycle === "failed" ? " Retry starts it again; Disable stops trying." : ""}
        </p>
      ) : null}
      {unused ? <p className="plugin-note" data-state="unavailable">{unused}</p> : null}
      {off && !unused ? <p className="plugin-note" data-state="unavailable">{LIFECYCLE_TEXT[plugin.lifecycle]}: enable it to use {point ? POINT_NOUN[point] : "it"} from {plugin.name}.</p> : null}
      <Capabilities plugin={plugin} />
      <Permissions plugin={plugin} />
      {isSource && sharesFolders(plugin) ? <Folders plugin={plugin} run={run} /> : null}
      {plugin.capabilities?.includes("index") ? <ScanSection plugin={plugin} /> : null}
      <Settings plugin={plugin} run={run} />
      <Account plugin={plugin} run={run} />
    </li>
  );
}

function summary(plugins: readonly PluginInfo[]): string {
  const ready = plugins.filter((plugin) => plugin.lifecycle === "ready").length;
  const failed = plugins.filter((plugin) => plugin.lifecycle === "failed").length;
  const off = plugins.filter((plugin) => OFF.includes(plugin.lifecycle)).length;
  return [`${plugins.length} installed`, `${ready} ready`, failed ? `${failed} failed` : "", off ? `${off} off` : ""].filter(Boolean).join(" · ");
}

/** Plugins (Studio sheet): lifecycle, what each can do, its access, shared folders, library scans, settings and account. */
export function PluginsPanel() {
  const { list, retry } = usePluginList();
  const [problem, setProblem] = useState<string | null>(null);

  const run: RunAction = async (name, action) => {
    setProblem(null);
    try { await action(); } catch (error) { setProblem(`${name}: ${error instanceof Error ? error.message : String(error)}`); }
  };

  if (list.state === "pending") return <PanelBody label="Plugins" className="plugins"><Skeleton label="Loading plugins" lines={6} /></PanelBody>;
  if (list.state === "failed") {
    return (
      <PanelBody label="Plugins" className="plugins">
        <StateBlock kind="failed" title="Plugin host could not list the plugins" detail={list.message}>
          <button type="button" className="studio-button" onClick={retry}>Retry</button>
        </StateBlock>
      </PanelBody>
    );
  }
  const { plugins } = list;
  const groups = POINT_ORDER.map((point) => ({ point, plugins: plugins.filter((plugin) => plugin.extensionPoints[0] === point) })).filter((group) => group.plugins.length > 0);
  return (
    <PanelBody label="Plugins" className="plugins">
      <p className="plugins-summary">{plugins.length > 0 ? summary(plugins) : ""}</p>
      <p className="plugins-problem" role={problem ? "alert" : undefined}>{problem ? <><span aria-hidden="true">⚠ </span>{problem}</> : ""}</p>
      {plugins.length === 0 ? <StateBlock kind="empty" title="No plugins installed" detail="Plugins add song sources, effects, controller mappings and themes." /> : null}
      {groups.map((group) => (
        <section key={group.point} className="plugin-group" aria-labelledby={`plugin-group-${group.point}`}>
          <h3 className="plugin-group-title" id={`plugin-group-${group.point}`}>{POINT_TITLE[group.point]}</h3>
          <ul className="plugin-list">
            {group.plugins.map((plugin) => <PluginCard key={plugin.id} plugin={plugin} run={run} />)}
          </ul>
        </section>
      ))}
    </PanelBody>
  );
}
