import { Skeleton, StateBlock } from "@mint-studio/ui";
import { useEffect, useState } from "react";
import type { AuthState, Lifecycle, PluginInfo } from "../../bridge/host";
import { PanelBody } from "../../components/PanelBody";
import { useServices } from "../../services";
import { usePlugins } from "../../components/usePlugins";

const LIFECYCLE_TEXT: Record<Lifecycle, string> = {
  installed: "Installed", enabled: "Enabled", starting: "Starting", ready: "Ready", degraded: "Degraded", failed: "Failed", disabled: "Disabled",
};
const OFF: readonly Lifecycle[] = ["disabled", "installed"];

function Permissions({ plugin }: { plugin: PluginInfo }) {
  const { network, folders, keychain } = plugin.permissions;
  const none = network.length + folders.length + keychain.length === 0;
  return (
    <dl className="permissions">
      <div><dt>Network</dt><dd>{network.length ? network.join(", ") : "none"}</dd></div>
      <div><dt>Folders</dt><dd>{folders.length ? folders.map((folder) => (folder === "user-selected" ? "folders you pick" : "its own data")).join(", ") : "none"}</dd></div>
      <div><dt>Keychain</dt><dd>{keychain.length ? keychain.join(", ") : "none"}</dd></div>
      {none ? <div><dt>Access</dt><dd>Nothing beyond the app</dd></div> : null}
    </dl>
  );
}

function Folders({ plugin, run }: { plugin: PluginInfo; run: (name: string, action: () => Promise<unknown>) => Promise<void> }) {
  const { host } = useServices();
  const folders = plugin.grantedFolders ?? [];
  return (
    <div className="plugin-folders">
      <h4>Music folders</h4>
      {folders.length === 0 ? <p>No folder is shared with {plugin.name} yet.</p> : (
        <ul className="studio-list">
          {folders.map((folder) => (
            <li key={folder} className="studio-row">
              <span>{folder}</span>
              <button type="button" className="studio-button studio-button-danger" onClick={() => void run(plugin.name, () => host.revokeFolder(plugin.id, folder))}>Stop sharing {folder}</button>
            </li>
          ))}
        </ul>
      )}
      <button type="button" className="studio-button" onClick={() => void run(plugin.name, () => host.grantFolder(plugin.id))}>Share a folder with {plugin.name}…</button>
    </div>
  );
}

function Settings({ plugin, run }: { plugin: PluginInfo; run: (name: string, action: () => Promise<unknown>) => Promise<void> }) {
  const { host } = useServices();
  const settings = plugin.settings ?? [];
  const [draft, setDraft] = useState<Record<string, string | number | boolean>>({});
  if (settings.length === 0) return null;
  const valueOf = (key: string, current: string | number | boolean | null | undefined) => draft[key] ?? current ?? "";
  return (
    <form className="plugin-settings" onSubmit={(event) => { event.preventDefault(); void run(plugin.name, async () => { await host.configurePlugin(plugin.id, draft); setDraft({}); }); }}>
      <h4>Settings</h4>
      {settings.map((setting) => (
        <label key={setting.key} className="field">
          <span>{setting.label}{setting.required ? " (required)" : ""}</span>
          {setting.type === "boolean" ? (
            <input type="checkbox" checked={valueOf(setting.key, setting.value) === true} onChange={(event) => setDraft({ ...draft, [setting.key]: event.target.checked })} />
          ) : (
            <input
              className="studio-input"
              type={setting.type === "number" ? "number" : setting.type === "url" ? "url" : "text"}
              value={String(valueOf(setting.key, setting.value))}
              onChange={(event) => setDraft({ ...draft, [setting.key]: setting.type === "number" ? Number(event.target.value) : event.target.value })}
            />
          )}
        </label>
      ))}
      <button type="submit" className="studio-button" disabled={Object.keys(draft).length === 0}>Save settings for {plugin.name}</button>
    </form>
  );
}

function Account({ plugin, run }: { plugin: PluginInfo; run: (name: string, action: () => Promise<unknown>) => Promise<void> }) {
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
    <div className="plugin-account">
      <h4>Account</h4>
      {auth?.state === "signed-in" ? (
        <>
          <p>Signed in as {auth.account.name}.</p>
          <button type="button" className="studio-button" onClick={() => void run(plugin.name, () => refresh(() => host.signOut(plugin.id)))}>Sign out of {plugin.name}</button>
        </>
      ) : (
        <>
          <p>{auth?.state === "expired" ? "Your sign-in expired." : "Not signed in."}</p>
          <button type="button" className="studio-button" onClick={() => void run(plugin.name, () => refresh(() => host.signIn(plugin.id)))}>Sign in to {plugin.name} in your browser…</button>
        </>
      )}
    </div>
  );
}

export function PluginsPanel() {
  const { host } = useServices();
  const plugins = usePlugins();
  const [problem, setProblem] = useState<string | null>(null);

  const run = async (name: string, action: () => Promise<unknown>) => {
    setProblem(null);
    try { await action(); } catch (error) { setProblem(`${name}: ${error instanceof Error ? error.message : String(error)}`); }
  };

  if (plugins === null) return <PanelBody label="Plugins"><Skeleton label="Loading plugins" lines={4} /></PanelBody>;
  return (
    <PanelBody label="Plugins" className="plugins">
      {problem ? <p className="inline-error" role="alert">{problem}</p> : null}
      {plugins.length === 0 ? <StateBlock kind="empty" title="No plugins installed" detail="Plugins add song sources, effects and themes." /> : null}
      <ul className="studio-list plugin-list">
        {plugins.map((plugin) => {
          const off = OFF.includes(plugin.lifecycle);
          return (
            <li key={plugin.id} className="plugin" data-lifecycle={plugin.lifecycle}>
              <header className="plugin-head">
                <h3 className="plugin-name">{plugin.name} <span className="plugin-version">{plugin.version}</span></h3>
                <span className={`studio-badge${plugin.lifecycle === "failed" ? " studio-badge-danger" : plugin.lifecycle === "ready" ? " studio-badge-accent" : ""}`}>{plugin.lifecycle === "failed" ? "⚠ " : ""}{LIFECYCLE_TEXT[plugin.lifecycle]}</span>
              </header>
              <p className="plugin-desc">{plugin.description}</p>
              {plugin.statusMessage ? <p className="plugin-status">{plugin.statusMessage}</p> : null}
              <p className="plugin-points">Provides: {plugin.extensionPoints.join(", ")}</p>
              <Permissions plugin={plugin} />
              {plugin.auth?.kind === "folder" ? <Folders plugin={plugin} run={run} /> : null}
              <Settings plugin={plugin} run={run} />
              <Account plugin={plugin} run={run} />
              <div className="plugin-actions">
                {plugin.lifecycle === "failed" ? <button type="button" className="studio-button" onClick={() => void run(plugin.name, () => host.retryPlugin(plugin.id))}>Retry {plugin.name}</button> : null}
                <button type="button" className="studio-button" onClick={() => void run(plugin.name, () => host.setPluginEnabled(plugin.id, off))}>{off ? `Enable ${plugin.name}` : `Disable ${plugin.name}`}</button>
              </div>
            </li>
          );
        })}
      </ul>
    </PanelBody>
  );
}
