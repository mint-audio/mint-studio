import { useEffect, useState } from "react";
import type { PluginInfo } from "../bridge/host";
import { useServices } from "../services";

/** The plugin list kept current by the host's change events; `null` until the first answer. */
export function usePlugins(): readonly PluginInfo[] | null {
  const { host } = useServices();
  const [plugins, setPlugins] = useState<readonly PluginInfo[] | null>(null);
  useEffect(() => {
    let live = true;
    const refresh = () => host.listPlugins().then((next) => live && setPlugins(next), () => live && setPlugins([]));
    void refresh();
    const off = host.onPluginsChanged(() => void refresh());
    return () => { live = false; off(); };
  }, [host]);
  return plugins;
}
