import { useEffect, useState } from "react";
import type { AuthState, PluginInfo } from "../../bridge/host";
import type { JobCounts } from "../../bridge/library";
import { useServices } from "../../services";
import { CAPABILITY, CAPABILITY_ORDER, FOLDER_TEXT } from "./pluginText";
import { useSourceScan } from "./useSourceScan";

/** Runs a plugin action and reports its failure on the panel's line. */
export type RunAction = (name: string, action: () => Promise<unknown>) => Promise<void>;

const count = new Intl.NumberFormat();

export function Capabilities({ plugin }: { plugin: PluginInfo }) {
  const capabilities = CAPABILITY_ORDER.filter((one) => plugin.capabilities?.includes(one));
  if (capabilities.length === 0) return null;
  return (
    <ul className="plugin-caps" aria-label={`What ${plugin.name} can do`}>
      {capabilities.map((one) => (
        <li key={one} className="plugin-cap" data-new={one === "index" || one === "locate" || undefined} title={CAPABILITY[one].detail}>
          <span className="plugin-cap-label">{CAPABILITY[one].label}</span>
          <span className="visually-hidden">: {CAPABILITY[one].detail}</span>
        </li>
      ))}
    </ul>
  );
}

export function Permissions({ plugin }: { plugin: PluginInfo }) {
  const { network, folders, keychain } = plugin.permissions;
  return (
    <dl className="plugin-access">
      <div><dt>Network</dt><dd>{network.length ? network.join(", ") : "none"}</dd></div>
      <div><dt>Folders</dt><dd>{folders.length ? folders.map((folder) => FOLDER_TEXT[folder]).join(", ") : "none"}</dd></div>
      <div><dt>Keychain</dt><dd>{keychain.length ? keychain.join(", ") : "none"}</dd></div>
    </dl>
  );
}

/** Whether the plugin reads folders the user shares with it (a Local files style source). */
export const sharesFolders = (plugin: PluginInfo): boolean => plugin.auth?.kind === "folder" || plugin.permissions.folders.includes("user-selected");

export function Folders({ plugin, run }: { plugin: PluginInfo; run: RunAction }) {
  const { host } = useServices();
  const folders = plugin.grantedFolders ?? [];
  return (
    <section className="plugin-section" aria-label={`Folders shared with ${plugin.name}`}>
      <h5 className="plugin-section-title">Shared folders</h5>
      {folders.length === 0 ? (
        <p className="plugin-note" data-state="empty">No folder is shared with {plugin.name} yet.</p>
      ) : (
        <ul className="plugin-folders">
          {folders.map((folder) => (
            <li key={folder} className="plugin-folder">
              <span className="plugin-folder-path" title={folder}>{folder}</span>
              <button type="button" className="studio-button studio-button-ghost plugin-small" aria-label={`Stop sharing ${folder}`} onClick={() => void run(plugin.name, () => host.revokeFolder(plugin.id, folder))}>
                Stop sharing
              </button>
            </li>
          ))}
        </ul>
      )}
      <button type="button" className="studio-button plugin-small" aria-label={`Share a folder with ${plugin.name}…`} onClick={() => void run(plugin.name, () => host.grantFolder(plugin.id))}>
        Share a folder…
      </button>
    </section>
  );
}

function countsText(counts: JobCounts | null): string {
  if (!counts) return "";
  const parts: string[] = [];
  if (counts.seen !== undefined) parts.push(`${count.format(counts.seen)} seen`);
  if (counts.added) parts.push(`${count.format(counts.added)} added`);
  if (counts.updated) parts.push(`${count.format(counts.updated)} updated`);
  if (counts.relinked) parts.push(`${count.format(counts.relinked)} relinked`);
  if (counts.missing) parts.push(`${count.format(counts.missing)} missing`);
  if (counts.failed) parts.push(`${count.format(counts.failed)} failed`);
  return parts.join(" · ");
}

const clock = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

/** The library index of an `index` source: scan state from `library.job`, Scan now, Full rescan and Cancel. */
export function ScanSection({ plugin }: { plugin: PluginInfo }) {
  const { scan, start, cancel } = useSourceScan(plugin.id);
  const running = plugin.lifecycle === "ready" || plugin.lifecycle === "degraded";
  const title = `Library index for ${plugin.name}`;
  const actions = (again: string) => (
    <span className="plugin-scan-actions">
      <button type="button" className="studio-button plugin-small" aria-label={`${again} ${plugin.name}`} disabled={!running} onClick={() => start(false)}>{again}</button>
      <button type="button" className="studio-button studio-button-ghost plugin-small" aria-label={`Full rescan of ${plugin.name}`} disabled={!running} onClick={() => start(true)}>Full rescan</button>
    </span>
  );
  const body = () => {
    if (!running) return <p className="plugin-note" data-state="unavailable">Scans run while {plugin.name} is enabled and ready.</p>;
    switch (scan.state) {
      case "idle":
        return <div className="plugin-scan-line"><p className="plugin-note">Kept current as files change. No scan has run since the app started.</p>{actions("Scan now")}</div>;
      case "starting":
        return (
          <div className="plugin-scan-line" role="status" aria-label={`Starting a ${scan.full ? "full " : ""}scan of ${plugin.name}`}>
            <span className="studio-skeleton studio-skeleton-line plugin-scan-skeleton" aria-hidden="true" />
          </div>
        );
      case "running": {
        const share = scan.total ? Math.min(1, scan.done / scan.total) : null;
        const label = scan.total ? `Scanning ${count.format(scan.done)} of ${count.format(scan.total)}` : `Scanning, ${count.format(scan.done)} seen`;
        return (
          <div className="plugin-scan-run">
            <div className="plugin-scan-line">
              <p className="plugin-scan-title">{label}</p>
              <button type="button" className="studio-button plugin-small" aria-label={`Cancel the scan of ${plugin.name}`} onClick={cancel}>Cancel</button>
            </div>
            {share === null ? (
              <div className="plugin-scan-indeterminate" role="progressbar" aria-label={label} aria-valuetext={label}><span className="studio-skeleton studio-skeleton-line" aria-hidden="true" /></div>
            ) : (
              <div className="studio-progress" role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(share * 100)}>
                <div className="studio-progress-bar" style={{ width: `${share * 100}%` }} />
              </div>
            )}
            <p className="plugin-note plugin-scan-counts">{countsText(scan.counts) || "\u00a0"}</p>
          </div>
        );
      }
      case "done":
        return <div className="plugin-scan-line"><p className="plugin-note" data-state="done">Scanned at {clock(scan.at)}{scan.counts ? ` · ${countsText(scan.counts)}` : ""}</p>{actions("Scan again")}</div>;
      case "cancelled":
        return <div className="plugin-scan-line"><p className="plugin-note">Scan cancelled. Nothing was marked missing.</p>{actions("Scan now")}</div>;
      case "failed":
        return (
          <div className="plugin-scan-line">
            <p className="plugin-note" data-state="failed" role="alert"><span aria-hidden="true">⚠ </span>Scan failed ({scan.code}): {scan.message}</p>
            {actions("Retry scan")}
          </div>
        );
    }
  };
  return (
    <section className="plugin-section" aria-label={title}>
      <h5 className="plugin-section-title">Library index</h5>
      {body()}
    </section>
  );
}

export function Settings({ plugin, run }: { plugin: PluginInfo; run: RunAction }) {
  const { host } = useServices();
  const settings = plugin.settings ?? [];
  const [draft, setDraft] = useState<Record<string, string | number | boolean>>({});
  if (settings.length === 0) return null;
  const valueOf = (key: string, current: string | number | boolean | null | undefined) => draft[key] ?? current ?? "";
  return (
    <form className="plugin-section plugin-settings" aria-label={`Settings for ${plugin.name}`} onSubmit={(event) => { event.preventDefault(); void run(plugin.name, async () => { await host.configurePlugin(plugin.id, draft); setDraft({}); }); }}>
      <h5 className="plugin-section-title">Settings</h5>
      {settings.map((setting) => (
        <label key={setting.key} className={setting.type === "boolean" ? "plugin-check" : "field"}>
          {setting.type === "boolean" ? (
            <input type="checkbox" checked={valueOf(setting.key, setting.value) === true} onChange={(event) => setDraft({ ...draft, [setting.key]: event.target.checked })} />
          ) : null}
          <span>{setting.label}{setting.required ? " (required)" : ""}</span>
          {setting.type === "boolean" ? null : (
            <input
              className="studio-input"
              type={setting.type === "number" ? "number" : setting.type === "url" ? "url" : "text"}
              value={String(valueOf(setting.key, setting.value))}
              onChange={(event) => setDraft({ ...draft, [setting.key]: setting.type === "number" ? Number(event.target.value) : event.target.value })}
            />
          )}
        </label>
      ))}
      <button type="submit" className="studio-button plugin-small" aria-label={`Save settings for ${plugin.name}`} disabled={Object.keys(draft).length === 0}>Save settings</button>
    </form>
  );
}

export function Account({ plugin, run }: { plugin: PluginInfo; run: RunAction }) {
  const { host } = useServices();
  const [auth, setAuth] = useState<AuthState | null>(null);
  const needsAccount = plugin.auth?.kind === "oidc-pkce" || plugin.auth?.kind === "token";
  const ready = plugin.lifecycle === "ready" || plugin.lifecycle === "degraded";
  useEffect(() => {
    if (!needsAccount || !ready) return;
    let live = true;
    host.authState(plugin.id).then((next) => live && setAuth(next), () => live && setAuth(null));
    return () => { live = false; };
  }, [host, plugin.id, needsAccount, ready]);
  if (!needsAccount || !ready) return null;
  const refresh = async (action: () => Promise<unknown>) => { await action(); setAuth(await host.authState(plugin.id)); };
  return (
    <section className="plugin-section" aria-label={`Account for ${plugin.name}`}>
      <h5 className="plugin-section-title">Account</h5>
      {auth?.state === "signed-in" ? (
        <div className="plugin-scan-line">
          <p className="plugin-note">Signed in as {auth.account.name}.</p>
          <button type="button" className="studio-button plugin-small" aria-label={`Sign out of ${plugin.name}`} onClick={() => void run(plugin.name, () => refresh(() => host.signOut(plugin.id)))}>Sign out</button>
        </div>
      ) : (
        <div className="plugin-scan-line">
          <p className="plugin-note" data-state="unavailable">{auth?.state === "expired" ? "Your sign-in expired." : "Not signed in: its songs stay hidden until you sign in."}</p>
          <button type="button" className="studio-button plugin-small" aria-label={`Sign in to ${plugin.name} in your browser…`} onClick={() => void run(plugin.name, () => refresh(() => host.signIn(plugin.id)))}>Sign in…</button>
        </div>
      )}
    </section>
  );
}
