import type { Accelerator, AcceleratorProvider } from "../../bridge/host";
import type { ProvisionStatus } from "../../bridge/setup";
import type { DeckSlot, Failure, StemRun } from "../../state/decks";

export const PROVIDER_LABEL: Readonly<Record<AcceleratorProvider, string>> = { cuda: "CUDA", directml: "DirectML", coreml: "Core ML", cpu: "CPU" };

const STAGE_LABEL = { load: "Reading the audio", split: "Splitting", encode: "Saving the stems" } as const;

/** Where a split stands: stage in words, 0–1, seconds left and the accelerator it runs on. */
export interface SplitProgress {
  readonly stage: string;
  readonly fraction: number;
  readonly etaSeconds: number | null;
  readonly run: StemRun | null;
}

/** What the rack shows for one deck. Each kind is one of DESIGN.md's states or the deck's live stems. */
export type RackView =
  | { readonly kind: "empty" }
  | { readonly kind: "loading" }
  | { readonly kind: "splitting"; readonly split: SplitProgress }
  | { readonly kind: "failed"; readonly failure: Failure; readonly run: StemRun | null }
  | { readonly kind: "unavailable"; readonly reason: string }
  /** The deck plays its full mix (a mix-only load); `split` while its stems are being split. */
  | { readonly kind: "mix"; readonly split: SplitProgress | null }
  | { readonly kind: "stems"; readonly run: StemRun | null; readonly cached: boolean };

/** Whether stems can be split on this machine: `null` while unknown, else a reason it cannot, or `""` when it can. */
export type SplitBlock = string | null;

/** The reason no split can run, or `""` when one can (DESIGN.md, Stem rack: unavailable means no stem model or no accelerator). */
export function splitBlock(accelerators: readonly Accelerator[] | null, status: ProvisionStatus | null): SplitBlock {
  if (accelerators === null || status === null) return null;
  if (!status.models.some((model) => model.state === "installed")) {
    return status.models.length === 0 ? "No stem model is known to this app." : "No stem model is installed.";
  }
  if (!accelerators.some((one) => one.state !== "unavailable")) return "Neither a GPU nor the CPU runtime can run the stem model.";
  return "";
}

/** The accelerator splits run on now: the active one, else the first available. */
export function activeAccelerator(accelerators: readonly Accelerator[] | null): Accelerator | null {
  return accelerators?.find((one) => one.state === "active") ?? accelerators?.find((one) => one.state === "available") ?? null;
}

/** The parts of a deck slot the rack reads (not its position, so the rack does not redraw on every `deck.state`). */
export type RackSlot = Pick<DeckSlot, "stage" | "failure" | "run" | "jobId" | "splitStage" | "splitFraction" | "etaSeconds" | "cached"> & {
  /** The engine plays stems (false after a mix-only load). */
  readonly hasStems: boolean;
};

/** A split's progress from the deck's own job (the loader's split) when it runs. */
export function slotSplit(slot: RackSlot): SplitProgress | null {
  if (slot.jobId === null || slot.splitFraction >= 1) return null;
  return {
    stage: slot.splitStage ? STAGE_LABEL[slot.splitStage] : "Waiting for the stem worker",
    fraction: slot.splitFraction,
    etaSeconds: slot.etaSeconds,
    run: slot.run,
  };
}

export const stageLabel = (stage: "load" | "split" | "encode" | null): string => (stage ? STAGE_LABEL[stage] : "Waiting for the stem worker");

/**
 * The rack's view of a deck: its load stage, whether the engine plays stems or the mix (`transport.stems` null after a mix-only
 * load), and `block` (from `splitBlock`) for decks that would need a split.
 */
export function rackView(slot: RackSlot, block: SplitBlock, mixSplit: SplitProgress | null): RackView {
  switch (slot.stage) {
    case "empty":
      return { kind: "empty" };
    case "failed":
      return { kind: "failed", failure: slot.failure ?? { component: "Stems", message: "The song could not be loaded." }, run: slot.run };
    case "loading":
      return { kind: "loading" };
    case "preparing": {
      const split = slotSplit(slot);
      if (block && slot.run === null) return { kind: "unavailable", reason: block };
      return split ? { kind: "splitting", split } : { kind: "loading" };
    }
    case "ready":
      if (!slot.hasStems) return { kind: "mix", split: slotSplit(slot) ?? mixSplit };
      return { kind: "stems", run: slot.run, cached: slot.cached };
  }
}

/** "about 12 s left", "about 2 min left"; null when unknown. */
export function etaText(seconds: number | null): string | null {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return null;
  if (seconds < 1) return "almost done";
  if (seconds < 90) return `about ${Math.ceil(seconds)} s left`;
  return `about ${Math.round(seconds / 60)} min left`;
}

export const providerLabel = (provider: string): string => PROVIDER_LABEL[provider as AcceleratorProvider] ?? provider.toUpperCase();

/** "CUDA · RTX 4070 (fell back from DirectML: …)" for a split's accelerator. */
export function runText(run: StemRun | null): string | null {
  if (!run) return null;
  return `${providerLabel(run.provider)} · ${run.device}${run.fallbackFrom ? ` (fell back: ${run.fallbackFrom})` : ""}`;
}
