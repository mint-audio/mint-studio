import { StateBlock } from "@mint-studio/ui";
import { useEffect, useState } from "react";
import type { PluginInfo } from "../../bridge/host";
import { useServices, useStore } from "../../services";
import { ErrorCode } from "../setup/ErrorCode";
import { folderSources, setupFlowFor } from "../setup/flow";

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

type Plugins = { readonly kind: "pending" } | { readonly kind: "ready"; readonly plugins: readonly PluginInfo[] } | { readonly kind: "failed"; readonly message: string };

/** The plugin list, kept current by the host's change events, with its failure kept (not turned into an empty list). */
function usePluginList(): { readonly plugins: Plugins; readonly retry: () => void } {
  const { host } = useServices();
  const [plugins, setPlugins] = useState<Plugins>({ kind: "pending" });
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    let live = true;
    const refresh = () => host.listPlugins().then(
      (next) => live && setPlugins({ kind: "ready", plugins: next }),
      (error: unknown) => live && setPlugins({ kind: "failed", message: messageOf(error) }),
    );
    void refresh();
    const off = host.onPluginsChanged(() => void refresh());
    return () => { live = false; off(); };
  }, [host, asked]);
  return { plugins, retry: () => { setPlugins({ kind: "pending" }); setAsked((n) => n + 1); } };
}

const RUNNING = new Set(["ready", "degraded", "starting"]);

/** The scan of one source: progress from `library.job`, Cancel, and the counts when done. */
function ScanStatus({ plugin }: { readonly plugin: PluginInfo }) {
  const services = useServices();
  const flow = setupFlowFor(services);
  const scan = useStore(flow.state, (state) => state.scan);
  if (scan.pluginId !== plugin.id) return null;
  if (scan.error) {
    return (
      <StateBlock kind="failed" title={`${plugin.name}: the scan failed`} detail={scan.error.message}>
        <button type="button" className="studio-button" onClick={() => void flow.scan(plugin.id)}>Retry</button>
        <ErrorCode code={scan.error.code} />
      </StateBlock>
    );
  }
  const event = scan.event;
  if (!event || event.state === "running") {
    const percent = event?.total ? (event.done / event.total) * 100 : undefined;
    return (
      <StateBlock kind="pending" title={`Scanning ${plugin.name}`} progress={percent} detail={event ? `${event.done}${event.total ? ` of ${event.total}` : ""} files looked at` : "Starting the scan"}>
        <button type="button" className="studio-button" onClick={() => void flow.cancelScan()}>Cancel scan</button>
      </StateBlock>
    );
  }
  if (event.state === "failed") {
    return (
      <StateBlock kind="failed" title={`${plugin.name}: the scan failed`} detail={event.error ? event.error.message : "The library did not say why."}>
        <button type="button" className="studio-button" onClick={() => void flow.scan(plugin.id)}>Retry</button>
        <ErrorCode code={event.error?.code} />
      </StateBlock>
    );
  }
  if (event.state === "cancelled") return <p className="settings-line settings-dim" role="status">Scan cancelled after {event.done} files. Songs found so far are in the library.</p>;
  const counts = event.counts ?? {};
  return (
    <p className="settings-line" role="status">
      <span className="settings-ok" aria-hidden="true">✓</span> Scanned {counts.seen ?? event.done} files: {counts.added ?? 0} added, {counts.updated ?? 0} updated, {counts.missing ?? 0} missing
      {counts.failed ? `, ${counts.failed} unreadable` : ""}.
    </p>
  );
}

function SourceFolders({ plugin }: { readonly plugin: PluginInfo }) {
  const services = useServices();
  const flow = setupFlowFor(services);
  const scanning = useStore(flow.state, (state) => state.scan.pluginId === plugin.id && !state.scan.error && (state.scan.event === null || state.scan.event.state === "running"));
  const [refusal, setRefusal] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const folders = plugin.grantedFolders ?? [];
  const act = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setRefusal(null);
    try { await action(); } catch (error) { setRefusal(messageOf(error)); } finally { setBusy(false); }
  };
  const add = () => act(async () => {
    const folder = await services.host.grantFolder(plugin.id);
    if (folder !== null) await flow.scan(plugin.id);
  });

  // Turned on (or retried) here, in place: Setup and Settings stay where they are, and the folder list follows once it runs.
  if (!RUNNING.has(plugin.lifecycle)) {
    const failed = plugin.lifecycle === "failed";
    return (
      <>
        <StateBlock
          kind={failed ? "failed" : "unavailable"}
          title={failed ? `${plugin.name} failed` : `${plugin.name} is turned off`}
          detail={plugin.statusMessage ?? `Turn it on to add music folders.${folders.length > 0 ? ` ${folders.length === 1 ? "Its folder stays" : `Its ${folders.length} folders stay`} shared while it is off.` : ""}`}
        >
          <button type="button" className="studio-button studio-button-primary" disabled={busy}
            onClick={() => void act(() => (failed ? services.host.retryPlugin(plugin.id) : services.host.setPluginEnabled(plugin.id, true)))}>
            {failed ? `Retry ${plugin.name}` : `Turn on ${plugin.name}`}
          </button>
        </StateBlock>
        <p className="settings-line" role={refusal ? "alert" : undefined}>{refusal ? <span className="settings-error">{plugin.name}: {refusal}</span> : null}</p>
      </>
    );
  }
  return (
    <div className="settings-source">
      {folders.length === 0 ? (
        <StateBlock kind="empty" title="No music folder yet" detail={`Choose the folder that holds your music; ${plugin.name} scans it and keeps watching it.`}>
          <button type="button" className="studio-button studio-button-primary" disabled={busy} onClick={() => void add()}>Choose a folder…</button>
        </StateBlock>
      ) : (
        <>
          <ul className="settings-folders" aria-label={`${plugin.name} folders`}>
            {folders.map((folder) => (
              <li key={folder}>
                <span className="settings-folder-path" title={folder}>{folder}</span>
                <button type="button" className="studio-button studio-button-ghost" disabled={busy} aria-label={`Remove ${folder}`} onClick={() => void act(() => services.host.revokeFolder(plugin.id, folder))}>Remove</button>
              </li>
            ))}
          </ul>
          <div className="settings-actions">
            <button type="button" className="studio-button" disabled={busy} onClick={() => void add()}>Add a folder…</button>
            <button type="button" className="studio-button" disabled={busy || scanning} onClick={() => void flow.scan(plugin.id)}>Scan again</button>
          </div>
        </>
      )}
      <p className="settings-line" role={refusal ? "alert" : undefined}>{refusal ? <span className="settings-error">{plugin.name}: {refusal}</span> : null}</p>
      <ScanStatus plugin={plugin} />
    </div>
  );
}

/** Music folders of every folder source, with add, remove and scan (DESIGN.md, Setup step 2; Settings, Library). */
export function MusicFolders() {
  const { plugins, retry } = usePluginList();
  if (plugins.kind === "pending") return <StateBlock kind="pending" title="Looking for music sources" />;
  if (plugins.kind === "failed") {
    return (
      <StateBlock kind="failed" title="Plugin host: sources could not be listed" detail={plugins.message}>
        <button type="button" className="studio-button" onClick={retry}>Retry</button>
      </StateBlock>
    );
  }
  const sources = folderSources(plugins.plugins);
  if (sources.length === 0) {
    return <StateBlock kind="unavailable" title="No source reads music folders" detail="Install or turn on the Local files source in Plugins." />;
  }
  return (
    <div className="settings-stack">
      {sources.map((plugin) => (
        <div key={plugin.id} className="settings-card" role="group" aria-label={plugin.name}>
          <h4 className="settings-card-title">{plugin.name}</h4>
          <SourceFolders plugin={plugin} />
        </div>
      ))}
    </div>
  );
}
