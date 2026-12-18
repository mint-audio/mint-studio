import type { CommandSpec, CommandShortcut, Registry, Workspace } from "../bridge/control";
import source from "../../../../schemas/fixtures/control-registry/valid/registry.json";

/** The shipped command registry (docs/control.md): the one list every surface (keys, help, palette, CLI, MCP) reads. */
export const REGISTRY = source as unknown as Registry;

const byId = new Map(REGISTRY.commands.map((spec) => [spec.id, spec]));

export function commandSpec(id: string): CommandSpec | undefined {
  return byId.get(id);
}

/** Whether a command may run in a workspace (Booth refuses `refused_workspace` for the rest). */
export function allowedIn(spec: CommandSpec, workspace: Workspace): boolean {
  return spec.workspaces.includes(workspace);
}

/** A shortcut's label as printed (the registry's US label; macOS shows Cmd for the primary modifier). */
export function shortcutLabel(shortcut: CommandShortcut, mac: boolean): string {
  return mac && shortcut.mods?.includes("primary") ? shortcut.key.replace(/\bCtrl\b/, "Cmd") : shortcut.key;
}
