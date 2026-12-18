import { SetupError, type ProvisionErrorCode, type ProvisionEvent, type SetupBridge } from "../setup";
import { call, subscribe } from "./ipc";

const asError = (code: string | null, message: string) => new SetupError((code ?? "install_io_failed") as ProvisionErrorCode, message);
const run = <T>(command: string, args?: Record<string, unknown>) => call<T>(command, args, asError);

/** The stems provisioner in the app shell (`setup_<verb>`, src/bridge/TAURI_COMMANDS.md). */
export class TauriSetup implements SetupBridge {
  status: SetupBridge["status"] = () => run("setup_status");
  plan: SetupBridge["plan"] = (request) => run("setup_plan", { input: request });
  consent: SetupBridge["consent"] = (asset) => run("setup_consent", { input: { asset } });
  recordConsent: SetupBridge["recordConsent"] = (asset, spdx) => run("setup_record_consent", { input: { asset, spdx } });
  install: SetupBridge["install"] = (jobId, asset, options) => run("setup_install", { input: { job_id: jobId, asset, accept_unverified_license: options.acceptUnverifiedLicense } });
  importFile: SetupBridge["importFile"] = (jobId, asset, path) => run("setup_import_file", { input: { job_id: jobId, asset, path } });
  inspectPack: SetupBridge["inspectPack"] = (dir) => run("setup_inspect_pack", { input: { dir } });
  importPack: SetupBridge["importPack"] = (jobId, packId, dir, confirmed) =>
    run("setup_import_pack", { input: { job_id: jobId, pack_id: packId, dir, confirmed_manifest_sha256: confirmed } });
  cancel: SetupBridge["cancel"] = (jobId) => run("setup_cancel", { input: { job_id: jobId } });
  discard: SetupBridge["discard"] = (asset) => run("setup_discard", { input: { asset } });
  useSources: SetupBridge["useSources"] = (path) => run("setup_use_sources", { input: { path } });
  firstRun: SetupBridge["firstRun"] = (modelId) => run("setup_first_run", { input: { model_id: modelId } });
  benchmark: SetupBridge["benchmark"] = (modelId, provider, force) => run("setup_benchmark", { input: { model_id: modelId, provider, force } });

  subscribe(listener: (event: ProvisionEvent) => void): () => void {
    return subscribe<ProvisionEvent>("setup://event", listener);
  }
}
