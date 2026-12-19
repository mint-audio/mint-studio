import type { AnalysisBridge } from "../bridge/analysis";
import type { ControlBridge, ControlDomain, Workspace } from "../bridge/control";
import type { DeckId } from "../bridge/engine";
import type { HostBridge } from "../bridge/host";
import type { LibraryBridge, Uid } from "../bridge/library";
import type { SetupBridge } from "../bridge/setup";
import type { SuggestBridge } from "../bridge/suggest";
import type { Studio } from "../state/studio";
import type { Store } from "../state/store";
import type { ViewState } from "../state/view";

/** The app-scope calls of the registry (`calls: ["app:<name>"]`), served by whatever is on screen: the workspace or a panel. */
export interface AppCalls {
  workspace(params: { readonly workspace?: Workspace }): void;
  focus_search(): void;
  browse(params: { readonly move: "up" | "down" | "enter" | "back" } | { readonly rows: number }): void;
  help_sheet(): void;
  palette(): void;
  panel_focus(params: { readonly backwards: boolean }): void;
  panel_open(params: { readonly panel: string }): void;
  panel_close(): void;
  deck_layout(params: { readonly count: 2 | 4 }): void;
  booth_lock(params: { readonly locked?: boolean }): void;
  dim(params: { readonly level: 100 | 70 | 45 }): void;
  deck_focus(params: { readonly deck: DeckId }): void;
  editor_open(params: { readonly track: Uid; readonly edit?: Uid | null }): void;
  library_reveal(params: { readonly track: Uid }): void;
  settings(): void;
  theme(params: { readonly theme: string }): void;
  fullscreen(): void;
  quit(): void;
}

export type AppCallName = keyof AppCalls;

/** Everything a handler reaches. */
export interface CommandContext {
  readonly studio: Studio;
  /** Sources and track preparation (stem splits). */
  readonly host: HostBridge;
  readonly library: LibraryBridge;
  readonly analysis: AnalysisBridge;
  readonly setup: SetupBridge;
  readonly suggest: SuggestBridge;
  readonly control: ControlBridge;
  readonly view: Store<ViewState>;
  /** The workspace on screen. */
  readonly workspace: () => Workspace;
  /** Calls an app-scope action; fails with `CommandFailure` when nothing on screen serves it. */
  app<Name extends AppCallName>(name: Name, ...params: Parameters<AppCalls[Name]>): unknown;
  /**
   * Calls an app-scope action once this command's answer is out: after a remote client has it, at once for the UI's own runs. For actions
   * that end the window (quit), so the answer is not lost with it. Fails now with `CommandFailure` when nothing on screen serves it.
   */
  afterAnswer<Name extends AppCallName>(name: Name, ...params: Parameters<AppCalls[Name]>): void;
}

/** A failure a handler reports with the domain that refused (docs/control.md, Errors: `failed` with `domain` and `domain_code`). */
export class CommandFailure extends Error {
  constructor(readonly domain: ControlDomain, readonly domainCode: string, message: string) {
    super(message);
    this.name = "CommandFailure";
  }
}

// Registry params are validated against the command's schema before a handler runs (by the Rust executor for remote clients, and by
// the typed callers in the UI), so a handler names the shape it receives.
export type Handler = (params: never, context: CommandContext) => unknown;
