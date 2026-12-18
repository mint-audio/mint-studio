import { useMemo } from "react";
import type { KeyBinding } from "../commands/keymap";
import { effectiveBindings } from "../panels/settings/keys";
import { preferencesFor } from "../panels/settings/preferences";
import { useServices, useStore } from "../services";

/**
 * The keys in use: the registry's defaults with the active profile's changes from Settings, Keyboard. The keymap fires these, and the
 * shortcuts sheet, the palette and the hint bar show them.
 */
export function useKeyBindings(): readonly KeyBinding[] {
  const services = useServices();
  const keys = useStore(preferencesFor(services).state, (state) => state.preferences.keys);
  return useMemo(() => effectiveBindings(keys), [keys]);
}
