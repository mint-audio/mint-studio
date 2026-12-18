import type { MenuAction } from "@mint-studio/ui";
import type { ControlResponse, Workspace } from "../bridge/control";
import type { Commands } from "../commands/executor";
import { isMac } from "../commands/keymap";
import { allowedIn, commandSpec, shortcutLabel } from "../commands/registry";

export interface CommandItemOptions {
  readonly workspace: Workspace;
  readonly params?: Readonly<Record<string, unknown>>;
  /** Replaces the registry's label (a menu that already names the deck says "Eject", not "Eject deck"). */
  readonly label?: string;
  /** Unique within the menu; defaults to the command id. */
  readonly id?: string;
  /** Whether anything is audible now (shell/audible.ts): in Booth a command that stops music then needs a hold, as in the palette. */
  readonly audible: boolean;
  /** Forces hold-to-confirm either way (a destructive library action in Studio). */
  readonly hold?: boolean;
  /** Destructive: drawn in `danger` with a warning mark. */
  readonly danger?: boolean;
  /** Disabled for a reason the registry cannot know ("Load a track first"). */
  readonly disabledReason?: string | undefined;
  readonly checked?: boolean;
  /** Told the registry's answer, so a refusal reaches the hint bar. */
  readonly onResult: (label: string, response: ControlResponse) => void;
}

/**
 * A menu item for a registry command: its label, default key, Booth hold rule and workspace refusal come from the registry, so a menu
 * never disagrees with the palette, the keymap or a controller mapping. Selecting it runs the command through the executor.
 */
export function commandItem(commands: Commands, command: string, options: CommandItemOptions): MenuAction {
  const spec = commandSpec(command);
  if (!spec) throw new Error(`No registry command "${command}"`);
  const label = options.label ?? spec.label;
  const refused = allowedIn(spec, options.workspace) ? undefined : `Not available in ${options.workspace === "booth" ? "Booth" : "Studio"}`;
  const disabledReason = refused ?? options.disabledReason;
  const params = options.params ?? {};
  // A shortcut bound to other params (deck 2's play key) is not this item's key.
  const shortcut = spec.shortcuts?.find((one) => Object.entries(one.params ?? {}).every(([name, value]) => params[name] === value));
  return {
    id: options.id ?? command,
    label,
    command,
    hint: label,
    shortcut: shortcut ? shortcutLabel(shortcut, isMac()) : undefined,
    disabled: disabledReason !== undefined,
    disabledReason,
    danger: options.danger,
    hold: options.hold ?? (options.workspace === "booth" && spec.stops_music && options.audible),
    ...(options.checked === undefined ? {} : { checked: options.checked }),
    onSelect: () => {
      void commands.run(command, params).then((response) => options.onResult(label, response));
    },
  };
}
