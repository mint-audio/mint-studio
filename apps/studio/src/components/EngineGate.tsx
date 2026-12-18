import { StateBlock } from "@mint-studio/ui";
import type { ReactNode } from "react";
import { useStudio } from "../services";

/**
 * Shows the engine-level states every audio panel shares: connecting (pending), disconnected (failed), no output device (unavailable).
 * Renders `children` only when none applies, or always when `needsOutput` is false and the engine is connected.
 */
export function EngineGate({ children, needsOutput = true, what }: { children: ReactNode; needsOutput?: boolean; what: string }) {
  const connection = useStudio((state) => state.connection);
  const outputAvailable = useStudio((state) => state.outputAvailable);
  if (connection === "connecting") return <StateBlock kind="pending" title="Connecting to the engine" detail={`${what}: shown as soon as it answers.`} />;
  // The cause and the Retry button live once, in the top bar's status pill; every panel repeating them hid the panels' own content.
  if (connection === "disconnected") return <StateBlock kind="unavailable" title="Audio engine is off" detail={`${what}: back as soon as it starts. The reason and Retry are at the top right.`} />;
  if (needsOutput && !outputAvailable) {
    return <StateBlock kind="unavailable" title="No output device" detail="The engine has no device to play to, so this is silent. Plug one in or choose an output in Setup." />;
  }
  return <>{children}</>;
}
