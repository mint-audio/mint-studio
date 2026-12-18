import { useCallback, useEffect, useState } from "react";
import type { Accelerator } from "../../bridge/host";
import type { ProvisionStatus } from "../../bridge/setup";
import { useServices } from "../../services";

/** What splits run on: the accelerators and the provisioned stem models, each pending (`null`), known, or failed with a message. */
export interface StemEnvironment {
  readonly accelerators: readonly Accelerator[] | null;
  readonly status: ProvisionStatus | null;
  /** Why the accelerators or the model status could not be read; null when both answered or are pending. */
  readonly error: string | null;
  retry(): void;
}

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** Reads accelerators and model status once, again after every finished provisioning job, and on `retry`. */
export function useStemEnvironment(): StemEnvironment {
  const { host, setup } = useServices();
  const [accelerators, setAccelerators] = useState<readonly Accelerator[] | null>(null);
  const [status, setStatus] = useState<ProvisionStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [round, setRound] = useState(0);

  useEffect(() => {
    let live = true;
    setError(null);
    host.accelerators().then((next) => live && setAccelerators(next), (cause: unknown) => live && setError(`Accelerators: ${messageOf(cause)}`));
    setup.status().then((next) => live && setStatus(next), (cause: unknown) => live && setError(`Stem models: ${messageOf(cause)}`));
    return () => { live = false; };
  }, [host, setup, round]);

  useEffect(() => setup.subscribe((event) => {
    if (event.type === "provision.done" || event.type === "provision.failed" || event.type === "provision.cancelled") setRound((value) => value + 1);
  }), [setup]);

  const retry = useCallback(() => {
    setAccelerators(null);
    setStatus(null);
    setRound((value) => value + 1);
  }, []);

  return { accelerators, status, error, retry };
}
