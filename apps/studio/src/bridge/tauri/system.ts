import type { SystemBridge } from "../system";
import { call } from "./ipc";

const asError = (code: string | null, message: string) => new Error(code ? `${message} (${code})` : message);

/** System dialogs and the file manager through the app shell (`system_<verb>`, src/bridge/TAURI_COMMANDS.md). */
export class TauriSystem implements SystemBridge {
  pickFile: SystemBridge["pickFile"] = (options) => call("system_pick_file", { input: options }, asError);
  pickFolder: SystemBridge["pickFolder"] = (options) => call("system_pick_folder", { input: options }, asError);
  pickSaveFile: SystemBridge["pickSaveFile"] = (options) => call("system_pick_save_file", { input: options }, asError);
  reveal: SystemBridge["reveal"] = (path) => call("system_reveal", { input: { path } }, asError);
}
