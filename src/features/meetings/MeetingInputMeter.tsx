import { useEffect, useState } from "react";
import { onMeetingInput } from "@/lib/ipc";

const MARKS = [-54, -46, -38, -30, -22, -14, -6];
type Signal = "waiting" | "quiet" | "active" | "missing";

const LABELS: Record<Signal, string> = {
  waiting: "Waiting for mic",
  quiet: "Mic quiet",
  active: "Audio detected",
  missing: "No mic input",
};

export function MeetingInputMeter({ compact = false }: { compact?: boolean }) {
  const [signal, setSignal] = useState<Signal>("waiting");
  const [db, setDb] = useState(-60);

  useEffect(() => {
    let disposed = false;
    let lastAudible = -Infinity;
    const markMissing = () => {
      setSignal("missing");
      setDb(-60);
    };
    let timeout = window.setTimeout(markMissing, 1800);
    const unlisten = onMeetingInput(level => {
      if (disposed || !Number.isFinite(level)) return;
      const now = performance.now();
      if (level >= -48) lastAudible = now;
      setSignal(now - lastAudible < 650 ? "active" : "quiet");
      setDb(level);
      window.clearTimeout(timeout);
      timeout = window.setTimeout(markMissing, 1800);
    });
    return () => {
      disposed = true;
      window.clearTimeout(timeout);
      void unlisten.then(stop => stop()).catch(console.error);
    };
  }, []);

  return (
    <span className="meeting-input" data-compact={compact} data-signal={signal}>
      <span className="meeting-input-bars" aria-hidden="true">
        {MARKS.map(mark => <span key={mark} data-lit={db >= mark} />)}
      </span>
      <span className="meeting-input-label" aria-live={compact ? "off" : "polite"}>{LABELS[signal]}</span>
    </span>
  );
}
