import { SuggestError, type SuggestBridge } from "../suggest";
import { call } from "./ipc";

const asError = (code: string | null, message: string) => new SuggestError(code ?? "internal", message);

/** Automix suggestions and transition previews through the app shell (`suggest_<verb>`, src/bridge/TAURI_COMMANDS.md). */
export class TauriSuggest implements SuggestBridge {
  suggest: SuggestBridge["suggest"] = (request) => call("suggest_run", { input: request }, asError);
  preview: SuggestBridge["preview"] = (request) => call("suggest_preview", { input: request }, asError);
  stopPreview: SuggestBridge["stopPreview"] = () => call("suggest_stop_preview", undefined, asError);
}
