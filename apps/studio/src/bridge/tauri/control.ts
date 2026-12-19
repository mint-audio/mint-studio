import { invoke } from "@tauri-apps/api/core";
import type { ControlBridge, ControlRequest, ControlResponse, LocalRunner, RemoteClient } from "../control";
import { rejection, subscribe } from "./ipc";

/** A request the executor forwards to the window, with the token to answer it by. */
interface ForwardedRequest {
  readonly token: number;
  readonly request: ControlRequest;
}

/** The control crate's live executor in the app shell (`control_<verb>`, src/bridge/TAURI_COMMANDS.md). */
export class TauriControl implements ControlBridge {
  async run(request: ControlRequest): Promise<ControlResponse> {
    try {
      return await invoke<ControlResponse>("control_run", { request });
    } catch (error) {
      return { ok: false, command: request.command, error: { code: "no_app", message: rejection(error).message } };
    }
  }

  serve(runner: LocalRunner): () => void {
    return subscribe<ForwardedRequest>("control://request", ({ token, request }) => {
      void runner(request).then(({ response, answered }) => {
        const delivered = invoke("control_answer", { token, response });
        if (answered) void delivered.then(answered, answered);
      });
    });
  }

  async setWorkspace(workspace: "studio" | "booth"): Promise<void> {
    await invoke("control_set_workspace", { workspace });
  }

  onClients(listener: (clients: readonly RemoteClient[]) => void): () => void {
    void invoke<RemoteClient[]>("control_clients").then(listener, () => listener([]));
    return subscribe<RemoteClient[]>("control://clients", listener);
  }
}
