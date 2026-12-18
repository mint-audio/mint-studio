import { useCallback, useEffect, useState } from "react";
import type { PluginInfo } from "../../bridge/host";
import { useServices } from "../../services";

export type PluginList =
  | { readonly state: "pending" }
  | { readonly state: "ready"; readonly plugins: readonly PluginInfo[] }
  | { readonly state: "failed"; readonly message: string };

/** The installed plugins, kept current by the host's change events; a failed listing stays failed (never an empty list) until Retry. */
export function usePluginList(): { readonly list: PluginList; retry(): void } {
  const { host } = useServices();
  const [list, setList] = useState<PluginList>({ state: "pending" });
  const [round, setRound] = useState(0);
  useEffect(() => {
    let live = true;
    const refresh = () => host.listPlugins().then(
      (plugins) => live && setList({ state: "ready", plugins }),
      (error: unknown) => live && setList({ state: "failed", message: error instanceof Error ? error.message : String(error) }),
    );
    void refresh();
    const off = host.onPluginsChanged(() => void refresh());
    return () => { live = false; off(); };
  }, [host, round]);
  const retry = useCallback(() => {
    setList({ state: "pending" });
    setRound((value) => value + 1);
  }, []);
  return { list, retry };
}
