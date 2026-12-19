import { useEffect, useState } from "react";
import { ALL_DECKS, type DeckId } from "../bridge/engine";
import { DECK_LETTER } from "../components/format";
import { useServices, useStudio } from "../services";

interface Dropouts {
  readonly late: number;
  readonly starved: number;
  readonly worstWakeMs: number;
}

type Ahead = "ok" | "low" | "starved";

/**
 * Engine health in the top bar: connection, output, dropouts (`xrun`, with late and starved counts and the worst wake-up) and decks whose
 * render-ahead runs low (`render.ahead`). The engine reports no callback load figure, so none is shown. With no output device nothing can be
 * heard to drop out, so dropouts are neither shown nor counted against the state until an output opens.
 */
export function EngineHealth() {
  const { engine } = useServices();
  const connection = useStudio((state) => state.connection);
  const available = useStudio((state) => state.outputAvailable);
  const xruns = useStudio((state) => (state.outputAvailable ? state.xruns : 0));
  const reason = useStudio((state) => state.disconnectReason);
  const [dropouts, setDropouts] = useState<Dropouts | null>(null);
  const [ahead, setAhead] = useState<Readonly<Partial<Record<DeckId, Ahead>>>>({});

  useEffect(() => engine.subscribe((message) => {
    if (message.kind === "connection") {
      setDropouts(null);
      setAhead({});
      return;
    }
    const { event } = message;
    if (event.event === "xrun") setDropouts({ late: event.late_count, starved: event.starved_count, worstWakeMs: event.worst_wake_ms });
    if (event.event === "render.ahead") setAhead((all) => (all[event.deck] === event.state ? all : { ...all, [event.deck]: event.state }));
  }), [engine]);

  const starving = ALL_DECKS.filter((deck) => ahead[deck] === "starved" || ahead[deck] === "low");
  const state = connection !== "connected" ? connection : !available ? "unavailable" : xruns > 0 || starving.length > 0 ? "warning" : "ok";
  const label = connection === "connecting" ? "Connecting" : connection === "disconnected" ? "Audio engine off" : !available ? "No output" : "Audio OK";
  const details = [
    dropouts && available ? `Dropouts since the output opened: ${xruns} (late ${dropouts.late}, starved ${dropouts.starved}, worst wake-up ${dropouts.worstWakeMs.toFixed(1)} ms)` : null,
    starving.length > 0 ? `Render-ahead low on ${starving.map((deck) => `deck ${DECK_LETTER[deck]}`).join(", ")}` : null,
  ].filter(Boolean).join(" · ");
  return (
    <div className="health" data-state={state} role="status" aria-label={`Audio engine: ${label}${xruns > 0 ? `, ${xruns} dropouts` : ""}`} data-hint={details || `Audio engine: ${label}`}>
      <span className="health-dot" aria-hidden="true" />
      <span className="health-label">{label}</span>
      {/* A narrow bar keeps a word with the dot, never the colour alone. */}
      {state === "ok" ? <span className="health-short" aria-hidden="true">OK</span> : null}
      {connection === "disconnected" && reason ? <span className="health-reason" title={reason}>{reason}</span> : null}
      {xruns > 0 ? <span className="health-badge">{xruns} dropout{xruns === 1 ? "" : "s"}</span> : null}
      {starving.length > 0 ? <span className="health-badge">Low buffer {starving.map((deck) => DECK_LETTER[deck]).join(" ")}</span> : null}
      {connection === "disconnected" ? <button type="button" className="studio-button studio-button-ghost health-retry" onClick={() => engine.reconnect()}>Retry</button> : null}
    </div>
  );
}
