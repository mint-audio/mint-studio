import { AnalysisError } from "../bridge/analysis";
import type { BoundFrom, CommandSpec, ControlBridge, ControlFailure, ControlRequest, ControlResponse, LocalRun, Workspace } from "../bridge/control";
import { EngineCommandError } from "../bridge/engine";
import { HostError } from "../bridge/host";
import { LibraryError } from "../bridge/library";
import { SetupError } from "../bridge/setup";
import { SuggestError } from "../bridge/suggest";
import { Store } from "../state/store";
import { APP_HANDLERS } from "./handlers/app";
import { ENGINE_HANDLERS } from "./handlers/engine";
import { LIBRARY_HANDLERS } from "./handlers/library";
import { allowedIn, commandSpec } from "./registry";
import { CommandFailure, type AppCallName, type AppCalls, type CommandContext, type Handler } from "./types";

/** Every command the UI runs itself. */
export const HANDLERS: Readonly<Record<string, Handler>> = { ...ENGINE_HANDLERS, ...LIBRARY_HANDLERS, ...APP_HANDLERS };

/**
 * Commands the Rust executor runs (docs/control.md, Undo: one stack shared with remote clients), whatever the UI could do itself:
 * undoable ones, jobs, and those whose domain the UI cannot reach (offline render, set compile, scripts, inspect, the job table, files by
 * path, which the webview cannot read or hash, and folders granted to source plugins by path, which only the app's plugin host takes).
 */
const EXECUTOR_ONLY = new Set([
  "app.script", "app.undo", "app.redo", "app.inspect", "app.version", "app.jobs", "app.job.cancel", "crate.build", "set.plan", "set.play", "set.stop",
  "track.relocate", "track.lookup", "track.add", "export.track", "export.set", "library.source.grant", "library.source.revoke",
]);

/**
 * Jobs the UI starts itself, in the desktop app too: their panels follow the owner's own job ids (library `library.job`, analysis
 * `analysis://event`), which the owner answers at once, where the executor's waiting answer comes only at the end. Remote clients still
 * run them as executor jobs.
 */
const UI_JOBS = new Set(["library.scan", "analysis.run"]);

const STORE_CALLS = new Set(["app:load_track", "app:waveform_zoom"]);

/** Offline renders this window waits on, as the hint bar names them (the executor answers them only at their end). */
const RENDERS: Readonly<Record<string, string>> = { "export.track": "Rendering track", "export.set": "Rendering set" };

/** A render this window started and is waiting on. */
export interface RunningRender {
  readonly id: number;
  readonly label: string;
}

export function runsInExecutor(spec: CommandSpec): boolean {
  return (spec.undoable || spec.job === true || EXECUTOR_ONLY.has(spec.id)) && !UI_JOBS.has(spec.id);
}

export interface CommandsOptions extends Omit<CommandContext, "app" | "afterAnswer" | "control"> {
  readonly control: ControlBridge;
  /** The workspace on screen (Booth refuses commands not marked for it). */
  readonly workspace: () => Workspace;
}

const isBound = (value: unknown): value is BoundFrom =>
  typeof value === "object" && value !== null && "$from" in value && Object.keys(value).length === 1;

function failureOf(error: unknown): ControlFailure {
  const message = error instanceof Error ? error.message : String(error);
  if (error instanceof CommandFailure) return { code: "failed", message, domain: error.domain, domain_code: error.domainCode };
  if (error instanceof EngineCommandError) {
    if (error.code === "disconnected") return { code: "no_app", message };
    return error.code === "cancelled" ? { code: "cancelled", message } : { code: "failed", message, domain: "engine", domain_code: error.code };
  }
  if (error instanceof LibraryError) return { code: "failed", message, domain: "library", domain_code: error.code };
  if (error instanceof AnalysisError) return { code: "failed", message, domain: "analysis", domain_code: error.code };
  if (error instanceof SetupError) return error.code === "cancelled" ? { code: "cancelled", message } : { code: "failed", message, domain: "stems", domain_code: error.code };
  if (error instanceof SuggestError) return { code: "failed", message, domain: "automix", domain_code: error.code };
  if (error instanceof HostError) return { code: "failed", message: `${error.pluginName}: ${message}`, domain: "library", domain_code: "source_failed" };
  return { code: "internal", message };
}

/**
 * The UI's command executor (docs/control.md): runs registry commands by id for keys, the palette, panels and remote clients'
 * app-scope requests, and hands the executor-owned ones to the Rust side.
 */
export class Commands {
  private readonly calls = new Map<AppCallName, AppCalls[AppCallName]>();
  private stopServing: (() => void) | null = null;
  private renderCount = 0;
  /** The offline renders (`export.track`, `export.set`) this window started that have not answered yet. */
  readonly renders = new Store<readonly RunningRender[]>([]);

  constructor(private readonly options: CommandsOptions) {}

  /** The app-scope call serving `name`; fails when nothing on screen serves it. */
  private served(name: AppCallName): (...args: unknown[]) => unknown {
    const call = this.calls.get(name) as ((...args: unknown[]) => unknown) | undefined;
    if (!call) throw new CommandFailure("app", "not_shown", `Nothing on screen handles ${name.replace(/_/g, " ")} right now.`);
    return call;
  }

  /** Serves an app-scope call (`app:<name>` in the registry) while the caller is on screen. Returns the unregister. */
  provide<Name extends AppCallName>(name: Name, call: AppCalls[Name]): () => void {
    this.calls.set(name, call);
    return () => {
      if (this.calls.get(name) === call) this.calls.delete(name);
    };
  }

  /**
   * Whether a command can run now: an app-scope call needs something on screen serving it (the palette, the library's search). The
   * deck loader and the waveform zoom are served by the stores themselves, and the executor serves its own (the plugin host's folders).
   */
  available(spec: CommandSpec): boolean {
    if (runsInExecutor(spec)) return true;
    return spec.calls.every((call) => !call.startsWith("app:") || STORE_CALLS.has(call) || this.calls.has(call.slice(4) as AppCallName));
  }

  /** Starts answering remote clients' app-scope requests the Rust executor forwards. */
  start(): void {
    this.stopServing = this.options.control.serve((request) => this.runHere(request));
  }

  stop(): void {
    this.stopServing?.();
    this.stopServing = null;
  }

  /** Fills `{"$from": …}` params from the selection and the focused deck; undefined when one has nothing to give. */
  bind(params: Readonly<Record<string, unknown>>): Readonly<Record<string, unknown>> | undefined {
    const view = this.options.view.get();
    const out: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(params)) {
      if (!isBound(value)) {
        out[key] = value;
        continue;
      }
      const bound = value.$from === "selection.tracks" ? (view.selection.tracks.length > 0 ? view.selection.tracks : undefined)
        : value.$from === "selection.crate" ? view.selection.crate ?? undefined
        : view.focusDeck ?? undefined;
      if (bound === undefined) return undefined;
      out[key] = bound;
    }
    return out;
  }

  /** Runs a registry command by id. Never throws: a refusal is the answer, in `control-response` shape. */
  run(command: string, params: Readonly<Record<string, unknown>> = {}): Promise<ControlResponse> {
    const request: ControlRequest = { command, params };
    const refused = this.check(request);
    if (refused) return Promise.resolve(refused);
    const spec = commandSpec(command)!;
    const render = RENDERS[command];
    if (render !== undefined) {
      const running: RunningRender = { id: (this.renderCount += 1), label: render };
      this.renders.update((all) => [...all, running]);
      return this.options.control.run(request).finally(() => this.renders.update((all) => all.filter((one) => one !== running)));
    }
    if (runsInExecutor(spec)) return this.options.control.run(request);
    // The UI's own run has no one to answer first: what waits for the answer runs now, and its failure is the answer.
    return this.runHere(request).then(({ response, answered }) => {
      try {
        answered?.();
        return response;
      } catch (error) {
        return { ok: false, command, error: failureOf(error) };
      }
    });
  }

  private check(request: ControlRequest): ControlResponse | null {
    const spec = commandSpec(request.command);
    const fail = (error: ControlFailure): ControlResponse => ({ ...(request.id === undefined ? {} : { id: request.id }), ok: false, command: request.command, error });
    if (!spec) return fail({ code: "unknown_command", message: `No command "${request.command}".` });
    if (!allowedIn(spec, this.options.workspace())) {
      return fail({ code: "refused_workspace", message: `"${spec.label}" is not available in the ${this.options.workspace() === "booth" ? "Booth" : "Studio"} workspace.` });
    }
    const params = request.params ?? {};
    const missing = (spec.params.required ?? []).find((name) => params[name] === undefined);
    if (missing) return fail({ code: "invalid_params", message: `"${spec.label}" needs ${missing}.`, param: missing });
    const unknown = Object.keys(params).find((name) => !spec.params.properties || !(name in spec.params.properties));
    if (unknown) return fail({ code: "invalid_params", message: `"${spec.label}" takes no ${unknown}.`, param: unknown });
    return null;
  }

  /** Runs a request with the UI's own handler: the UI's commands, and in the browser preview everything the mock executor hands back. */
  private async runHere(request: ControlRequest): Promise<LocalRun> {
    const refused = this.check(request);
    if (refused) return { response: refused };
    const id = request.id === undefined ? {} : { id: request.id };
    const handler = HANDLERS[request.command] as ((params: unknown, context: CommandContext) => unknown) | undefined;
    if (!handler) {
      return { response: { ...id, ok: false, command: request.command, error: { code: "no_app", message: "This command runs in the desktop app's executor." } } };
    }
    const after: (() => unknown)[] = [];
    const context: CommandContext = {
      ...this.options,
      app: (name, ...params) => this.served(name)(...params),
      afterAnswer: (name, ...params) => {
        const call = this.served(name);
        after.push(() => call(...params));
      },
    };
    try {
      const result = await handler(request.params ?? {}, context);
      const response: ControlResponse = { ...id, ok: true, command: request.command, result: result ?? null };
      return after.length === 0 ? { response } : { response, answered: () => after.forEach((call) => call()) };
    } catch (error) {
      return { response: { ...id, ok: false, command: request.command, error: failureOf(error) } };
    }
  }
}
