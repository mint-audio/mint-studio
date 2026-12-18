import type { ControlBridge, ControlRequest, ControlResponse, LocalRunner, RemoteClient, Workspace } from "../control";

/**
 * The browser has no Rust executor: requests run on the UI's own runner, so undoable commands apply but are not recorded (`app.undo`
 * answers `nothing_to_undo`), and no remote client ever attaches.
 */
export class MockControl implements ControlBridge {
  private runner: LocalRunner | null = null;
  workspace: Workspace = "studio";

  async run(request: ControlRequest): Promise<ControlResponse> {
    if (request.command === "app.undo" || request.command === "app.redo") {
      return { ok: false, command: request.command, error: { code: "nothing_to_undo", message: "Nothing to undo: the browser preview keeps no undo history." } };
    }
    if (!this.runner) return { ok: false, command: request.command, error: { code: "no_app", message: "The command executor is not running yet." } };
    return this.runner(request);
  }

  serve(runner: LocalRunner): () => void {
    this.runner = runner;
    return () => {
      if (this.runner === runner) this.runner = null;
    };
  }

  async setWorkspace(workspace: Workspace): Promise<void> {
    this.workspace = workspace;
  }

  onClients(listener: (clients: readonly RemoteClient[]) => void): () => void {
    listener([]);
    return () => undefined;
  }
}
