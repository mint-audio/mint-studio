// Typed mirror of docs/stems.md, App setup (stem-provision-status, stem-setup-plan, stem-provision-event, stem-consent, stem-first-run,
// stem-benchmark, stem-runtime-pack schemas).

export type ProviderId = "cuda" | "directml" | "coreml" | "cpu";
export type OsId = "windows" | "linux" | "macos";
export type AssetState = "installed" | "unchecked" | "partial" | "invalid" | "missing";
export type StemErrorCode =
  | "provider_load_failed" | "provider_timeout" | "provider_crashed" | "out_of_memory" | "model_missing" | "model_verification_failed"
  | "model_incompatible" | "decode_failed" | "gpu_busy" | "cache_io_failed" | "cancelled";

export interface ModelLicense {
  readonly spdx: string;
  /** True only after the licence of the weights was checked. */
  readonly verified: boolean;
  readonly url?: string;
}

/** `stem-provision-status#/$defs/asset`. */
export interface Asset {
  readonly kind: "model" | "analysis_model" | "runtime_pack";
  readonly id: string;
}

/** `stem-provision-status`. */
export interface ProvisionStatus {
  readonly schema_version: 1;
  readonly os: OsId;
  readonly models: readonly {
    readonly model_id: string; readonly name: string; readonly license: ModelLicense; readonly state: AssetState; readonly size_bytes: number;
    readonly downloaded_bytes: number; readonly source_configured: boolean; readonly pipeline?: readonly string[];
  }[];
  readonly analysis_models: readonly {
    readonly model_id: string; readonly name: string; readonly task: "beats" | "key"; readonly license: ModelLicense; readonly state: AssetState;
    readonly size_bytes: number; readonly downloaded_bytes: number; readonly source_configured: boolean;
  }[];
  readonly runtime_packs: readonly {
    readonly pack_id: string; readonly provider: ProviderId; readonly state: "installed" | "unmanaged" | "invalid" | "partial" | "missing";
    readonly ort_version?: string; readonly source_configured: boolean; readonly devices: readonly string[];
  }[];
}

export type SetupStep =
  | { readonly asset: Asset; readonly state: "ready"; readonly remaining_bytes: number; readonly license?: ModelLicense }
  | { readonly asset: Asset; readonly state: "needs_consent"; readonly remaining_bytes: number; readonly license: ModelLicense }
  | {
      readonly asset: Asset; readonly state: "blocked"; readonly remaining_bytes: number; readonly license?: ModelLicense; readonly blocked_code: "source_missing";
      /** One plain sentence: what is unavailable and what the user can do instead. */
      readonly blocked_reason: string;
    };

/** `stem-setup-plan`. */
export interface SetupPlan {
  readonly schema_version: 1;
  readonly os: OsId;
  readonly model_id: string;
  /** Why `expected` was chosen, in one sentence. */
  readonly reason: string;
  readonly expected: { readonly provider: ProviderId; readonly device: string; readonly projected_rtf?: number };
  readonly steps: readonly SetupStep[];
  readonly download_bytes: number;
  readonly benchmark_needed: boolean;
}

export type ProvisionErrorCode =
  | "source_missing" | "source_unreachable" | "source_failed" | "downloader_missing" | "checksum_mismatch" | "license_unverified" | "manifest_invalid"
  | "install_busy" | "install_io_failed" | "cancelled" | "pack_unconfirmed";

/** `stem-provision-event`: exactly one terminal event per install job. */
export type ProvisionEvent =
  | { readonly type: "provision.started"; readonly job_id: string; readonly asset: Asset; readonly total_bytes: number; readonly resumed_bytes: number }
  | {
      readonly type: "provision.progress"; readonly job_id: string; readonly asset: Asset; readonly stage: "download" | "verify";
      readonly done_bytes: number; readonly total_bytes: number; readonly fraction: number;
    }
  | { readonly type: "provision.done"; readonly job_id: string; readonly asset: Asset; readonly already_installed: boolean }
  | { readonly type: "provision.failed"; readonly job_id: string; readonly asset: Asset; readonly error_code: Exclude<ProvisionErrorCode, "cancelled">; readonly message: string }
  | { readonly type: "provision.cancelled"; readonly job_id: string; readonly asset: Asset };

/** One stored licence acceptance (`stem-consent#/properties/licenses/items`). */
export interface LicenseConsent {
  readonly asset: Asset;
  readonly spdx: string;
  readonly url?: string;
  readonly sha256: string;
  readonly accepted_at: string;
}

/** `stem-benchmark`: one (provider, device) measurement. */
export type Benchmark = {
  readonly provider: ProviderId;
  readonly device: { readonly index?: number; readonly name: string; readonly driver_version: string; readonly vram_total_mb?: number; readonly integrated?: boolean };
  readonly ort_version: string;
  readonly model_id: string;
  readonly model_sha256: string;
  readonly timeout_seconds: number;
  readonly peak_vram_mb?: number;
  readonly measured_at: string;
} & (
  | { readonly status: "ok"; readonly first_chunk_seconds: number; readonly steady_chunk_seconds: number; readonly projected_rtf: number; readonly blacklisted?: false }
  | { readonly status: "failed" | "timeout" | "crashed"; readonly error_code: StemErrorCode; readonly reason: string; readonly blacklisted: true; readonly first_chunk_seconds?: number; readonly steady_chunk_seconds?: number; readonly projected_rtf?: number }
);

/** `stem-first-run`. */
export interface FirstRun {
  readonly schema_version: 1;
  readonly model_id: string;
  readonly selected: { readonly provider: ProviderId; readonly device: string; readonly projected_rtf?: number };
  readonly fallback_from?: { readonly provider: Exclude<ProviderId, "cpu">; readonly error_code: StemErrorCode; readonly reason: string };
  readonly results: readonly Benchmark[];
  readonly seconds: number;
}

/** `stem-runtime-pack`: a dropped pack folder's `pack.json`, with the hash the user is asked to confirm. */
export interface RuntimePackPreview {
  readonly manifest: {
    readonly schema_version: 1; readonly pack: string; readonly provider: ProviderId; readonly os: OsId; readonly ort_version: string;
    readonly files: readonly { readonly name: string; readonly sha256: string; readonly size_bytes: number }[];
  };
  readonly manifest_sha256: string;
}

export class SetupError extends Error {
  constructor(readonly code: ProvisionErrorCode | StemErrorCode, message: string) {
    super(message);
    this.name = "SetupError";
  }
}

/** First-run provisioning of stem models, analysis models and runtime packs (docs/stems.md, App setup). Rejects with `SetupError`. */
export interface SetupBridge {
  status(): Promise<ProvisionStatus>;
  plan(request: { readonly model_id?: string; readonly analysis: boolean }): Promise<SetupPlan>;
  /** The stored acceptance for an asset, or null. */
  consent(asset: Asset): Promise<LicenseConsent | null>;
  recordConsent(asset: Asset, spdx: string): Promise<LicenseConsent>;
  /** Starts an install; progress and the one terminal event arrive on `subscribe` with `jobId`. */
  install(jobId: string, asset: Asset, options: { readonly acceptUnverifiedLicense: boolean }): Promise<void>;
  /** Places weights the user chose by hand (verified against the pinned hash). */
  importFile(jobId: string, asset: Asset, path: string): Promise<void>;
  inspectPack(dir: string): Promise<RuntimePackPreview>;
  importPack(jobId: string, packId: string, dir: string, confirmedManifestSha256: string): Promise<void>;
  cancel(jobId: string): Promise<void>;
  /** Drops resumable downloads of an asset. */
  discard(asset: Asset): Promise<void>;
  /** Uses another sources file (the plan is then asked again). */
  useSources(path: string): Promise<void>;
  /** Verifies the model and benchmarks every eligible provider; stored results are reused. */
  firstRun(modelId: string): Promise<FirstRun>;
  /** Re-benchmarks from Settings; `force` re-runs stored results. */
  benchmark(modelId: string, provider: ProviderId, force: boolean): Promise<readonly Benchmark[]>;
  subscribe(listener: (event: ProvisionEvent) => void): () => void;
}
