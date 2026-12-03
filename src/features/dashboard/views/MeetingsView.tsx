import { MeetingInputMeter } from "../../meetings/MeetingInputMeter";
import { StageProgress } from "../components/StageProgress";
import { useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import {
  Mic,
  Search,
  Square,
  Loader2,
  Trash2,
  ChevronDown,
  MessagesSquare,
  ListChecks,
  Gavel,
  ScrollText,
  AlignLeft,
  ClipboardCopy,
  Pencil,
  User,
  RefreshCcw,
  X,
  AudioLines,
  Download,
} from "lucide-react";
import { UsersIcon } from '@heroicons/react/24/outline'
import { MeetingRecord } from "../../../types";
import {
  getMeetings,
  getAsrConnection,
  CUSTOM_ASR_ID,
  type ProviderConnection,
  getMeetingRecordingPath,
  retryMeetingTranscription,
  exportMeetingRecording,
  deleteMeeting,
  updateMeeting,
  startMeetingRecording,
  stopMeetingRecording,
  cancelMeetingRecording,
  getMeetingStartMs,
  getSettings,

  updateSettings,
  isModelDownloaded,
  downloadModel,
  updateMeetingActionItems,
  regenerateMeetingSummary,
  ModelState,
} from "../../../lib/ipc";
import { PageHeader } from "../components/PageHeader";
import { SettingIcon } from "../components/SettingIcon";
import { EmptyState } from "../components/EmptyState";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { ALL_MODEL_IDS, MODEL_NAMES } from "./ModelsView";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
  DialogFooter,
} from "@/components/ui/dialog";
import { cn } from "@/lib/utils";

type MeetingState = "idle" | "recording" | "transcribing" | "summarizing";

function formatDuration(seconds: number) {
  const mins = Math.floor(seconds / 60);
  const secs = Math.floor(seconds % 60);
  return mins > 0 ? `${mins}m ${secs}s` : `${secs}s`;
}

function formatElapsed(seconds: number) {
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60).toString().padStart(2, "0");
  const s = Math.floor(seconds % 60).toString().padStart(2, "0");
  return h > 0 ? `${h}:${m}:${s}` : `${m}:${s}`;
}

function formatDate(ms: number) {
  return new Date(ms).toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

function toMarkdown(m: MeetingRecord): string {
  const lines = [`# ${m.title}`, "", `${new Date(m.timestamp_ms).toLocaleString()} · ${formatDuration(m.duration_seconds)}`];
  if (m.summary) lines.push("", "## Summary", "", m.summary);
  if (m.minutes.length) lines.push("", "## Minutes", "", ...m.minutes.map((x) => `- ${x}`));
  if (m.decisions.length) lines.push("", "## Decisions", "", ...m.decisions.map((x) => `- ${x}`));
  if (m.action_items.length) lines.push("", "## Action Items", "", ...m.action_items.map((x) => `- [ ] ${x}`));
  lines.push("", "## Transcript", "", m.transcript);
  return lines.join("\n");
}

function Section({ icon: Icon, title, children }: { icon: typeof ListChecks; title: string; children: React.ReactNode }) {
  return (
    <section className="meeting-note-section" data-kind={title}>
      <h3 className="flex items-center gap-2 text-sm font-semibold text-foreground">
        <Icon size={15} /> {title}
      </h3>
      {children}
    </section>
  );
}

// Any "[mm:ss] Label: text" line — labels may be renamed ("Srikar"), not just "Speaker N".
const SPEAKER_LINE = /^\[(\d+:\d{2}(?::\d{2})?)\] ([^:]{1,40}): (.*)$/;

function speakerLabels(text: string): string[] {
  const labels: string[] = [];
  for (const line of text.split("\n")) {
    const m = SPEAKER_LINE.exec(line);
    if (m && !labels.includes(m[2])) labels.push(m[2]);
  }
  return labels;
}
// The one place colour carries data rather than decorating: it's what tells two
// speakers apart down a transcript. Left saturated on purpose.
const SPEAKER_COLORS = [
  "text-sky-400",
  "text-violet-400",
  "text-amber-400",
  "text-emerald-400",
  "text-rose-400",
  "text-cyan-400",
];

function TranscriptView({ text, autoScroll = false, seek }: { text: string; autoScroll?: boolean; seek?: (seconds: number) => void }) {
  const boxRef = useRef<HTMLDivElement>(null);
  // While turns stream in during processing, keep the newest one in view.
  useEffect(() => {
    if (autoScroll && boxRef.current) boxRef.current.scrollTop = boxRef.current.scrollHeight;
  }, [text, autoScroll]);
  const lines = text.split("\n");
  const parsed = lines.map((l) => SPEAKER_LINE.exec(l));
  const order = speakerLabels(text);
  if (!parsed.some(Boolean)) {
    return (
      <p className="max-h-64 overflow-y-auto whitespace-pre-wrap rounded-lg bg-background p-3 text-[12.5px] leading-relaxed text-foreground/70">
        {text}
      </p>
    );
  }
  return (
    <div ref={boxRef} className="max-h-64 overflow-y-auto rounded-lg bg-background p-3 space-y-2">
      {lines.map((line, i) => {
        const m = parsed[i];
        if (!m) {
          return line.trim() ? (
            <p key={i} className="text-[12.5px] leading-relaxed text-foreground/70">{line}</p>
          ) : null;
        }
        const [, ts, speaker, content] = m;
        const color = SPEAKER_COLORS[Math.max(order.indexOf(speaker), 0) % SPEAKER_COLORS.length];
        return (
          <p key={i} className="text-[12.5px] leading-relaxed text-foreground/70">
            {seek ? (
              <button type="button" aria-label={`Play from ${ts}`} onClick={() => seek(ts.split(":").reduce((seconds, part) => seconds * 60 + Number(part), 0))}
                className="mr-2 rounded px-1 font-mono text-xs tabular-nums text-steelIce underline underline-offset-2 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring">
                {ts}
              </button>
            ) : <span className="mr-2 font-mono text-xs tabular-nums text-muted-foreground">{ts}</span>}
            <span className={cn("font-medium", color)}>{speaker}</span>
            <span className="text-muted-foreground/60"> · </span>
            {content}
          </p>
        );
      })}
    </div>
  );
}

function MeetingRecording({ id, player }: { id: string; player: React.RefObject<HTMLAudioElement | null> }) {
  const [source, setSource] = useState("");
  const [error, setError] = useState("");
  const [exporting, setExporting] = useState(false);

  useEffect(() => {
    let active = true;
    getMeetingRecordingPath(id).then(
      path => { if (active) setSource(convertFileSrc(path)); },
      failure => { if (active) setError(String(failure)); },
    );
    return () => { active = false; };
  }, [id]);

  const exportRecording = async () => {
    setExporting(true);
    try {
      if (await exportMeetingRecording(id)) toast.success("Recording exported");
    } catch (failure) {
      toast.error(`Could not export recording. ${String(failure)}`);
    } finally {
      setExporting(false);
    }
  };

  return (
    <Section icon={AudioLines} title="Recording">
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
      <div className="flex flex-wrap items-center gap-3">
        {source && <audio ref={player} controls preload="metadata" src={source} aria-label="Meeting recording"
          className="min-w-0 flex-1 basis-56" onError={() => setError("Could not play the recording")} />}
        <Button variant="outline" size="sm" onClick={exportRecording} disabled={exporting}>
          <Download size={14} /> Export WAV
        </Button>
      </div>
    </Section>
  );
}

function BulletList({ items }: { items: string[] }) {
  return (
    <ul className="space-y-1.5">
      {items.map((item, i) => (
        <li key={i} className="flex gap-2.5 text-[13px] leading-relaxed text-foreground/85">
          <span className="mt-[7px] h-1 w-1 shrink-0 rounded-full bg-steelIce/70" />
          {item}
        </li>
      ))}
    </ul>
  );
}

interface Props {
  /// Download status per model id, hoisted in Dashboard and shared with
  /// ModelsView — a meeting can only use an engine that is actually on disk.
  modelStatus: Record<string, ModelState>;
  onSpeechModels?: () => void;
}

export function MeetingsView({ modelStatus, onSpeechModels }: Props) {
  const [meetings, setMeetings] = useState<MeetingRecord[] | null>(null);
  const [state, setState] = useState<MeetingState>("idle");
  const [elapsed, setElapsed] = useState(0);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<MeetingRecord | null>(null);
  const player = useRef<HTMLAudioElement>(null);

  const seekRecording = (seconds: number) => {
    const audio = player.current;
    if (!audio || audio.error) return;
    audio.currentTime = seconds;
    void audio.play().catch(() => toast.error("Could not play the recording"));
  };
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  // Wall-clock start of the current recording — shared source of truth with
  // the HUD's timer, so both show the same elapsed time even if this page
  // mounts after the meeting already started.
  const meetingStartRef = useRef(0);

  const [diarize, setDiarize] = useState(false);
  const [providerSpeakerMode, setProviderSpeakerMode] = useState<"provider" | "diarized-json" | null>(null);
  const [transcribeTarget, setTranscribeTarget] = useState<MeetingRecord | null>(null);
  const [meetingEngine, setMeetingEngine] = useState<string | null>(null);
  const [speechProvider, setSpeechProvider] = useState<ProviderConnection | null>(null);
  const [savingEngine, setSavingEngine] = useState(false);
  const downloadedEngines = ALL_MODEL_IDS.filter((id) => modelStatus[id] === "complete");

  // Re-reads settings before writing for the same reason toggleDiarize does:
  // this view holds one field, not the whole object.
  const saveMeetingEngine = async (id: string | null) => {
    setSavingEngine(true);
    try {
      const latest = await getSettings();
      await updateSettings({ ...latest, meeting_engine_id: id });
      setMeetingEngine(id);
    } catch (e) {
      console.error(e);
      toast.error(`Could not save meeting model. ${String(e)}`);
    } finally { setSavingEngine(false); }
  };

  const [downloadingDiar, setDownloadingDiar] = useState(false);
  const [progress, setProgress] = useState("");
  // Turns streamed from the diarized pass, shown while the meeting processes.
  // Cleared once the finished record arrives.
  const [partial, setPartial] = useState<string[]>([]);
  const [retrying, setRetrying] = useState(false);
  const [retranscribingId, setRetranscribingId] = useState<string | null>(null);
  const [regeneratingId, setRegeneratingId] = useState<string | null>(null);
  const [speakerCountDialogOpen, setSpeakerCountDialogOpen] = useState(false);
  const [speakerCountInput, setSpeakerCountInput] = useState("");

  // Semantic search state
  const [searchQuery, setSearchQuery] = useState("");
  // Edit mode: title, transcript, and speaker renames are user-correctable.
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editTitle, setEditTitle] = useState("");
  const [editTranscript, setEditTranscript] = useState("");
  const [savingEdit, setSavingEdit] = useState(false);

  const startEdit = (m: MeetingRecord) => {
    setEditingId(m.id);
    setEditTitle(m.title);
    setEditTranscript(m.transcript);
  };

  const saveEdit = async () => {
    if (!editingId) return;
    const title = editTitle.trim() || "Untitled meeting";
    setSavingEdit(true);
    try {
      if (!await updateMeeting(editingId, title, editTranscript)) throw new Error("Meeting no longer exists");
      setMeetings(
        (ms) =>
          ms?.map((x) => (x.id === editingId ? { ...x, title, transcript: editTranscript } : x)) ??
          null
      );
      setEditingId(null);
      toast.success("Meeting updated");
    } catch (e) {
      toast.error("Failed to save: " + e);
    } finally {
      setSavingEdit(false);
    }
  };

  const [pendingActions, setPendingActions] = useState<Set<string>>(new Set());
  const toggleActionItem = async (meeting: MeetingRecord, index: number) => {
    if (pendingActions.has(meeting.id)) return;
    setPendingActions(current => new Set(current).add(meeting.id));
    const items = [...meeting.action_items];
    let text = items[index];
    if (text.startsWith("[x] ")) {
      text = text.slice(4);
    } else if (text.startsWith("[ ] ")) {
      text = "[x] " + text.slice(4);
    } else {
      text = "[x] " + text;
    }
    items[index] = text;

    setMeetings((ms) => ms?.map((x) => (x.id === meeting.id ? { ...x, action_items: items } : x)) ?? null);
    
    try {
      if (!await updateMeetingActionItems(meeting.id, items)) throw new Error("Meeting no longer exists");
    } catch (e) {
      setMeetings(current => current?.map(item => item.id === meeting.id ? { ...item, action_items: meeting.action_items } : item) ?? null);
      toast.error("Failed to update action item: " + e);
    } finally {
      setPendingActions(current => { const next = new Set(current); next.delete(meeting.id); return next; });
    }
  };

  const renameSpeaker = (oldLabel: string, newName: string) => {
    const name = newName.trim();
    if (!name || name === oldLabel) return;
    if (name.includes(":") || name.length > 40) {
      toast.error("Use a speaker name of up to 40 characters without a colon");
      return;
    }
    const escaped = oldLabel.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const re = new RegExp(`^(\\[\\d+:\\d{2}(?::\\d{2})?\\] )${escaped}: `);
    setEditTranscript((t) =>
      t
        .split("\n")
        .map((line) => line.replace(re, (_, timestamp: string) => `${timestamp}${name}: `))
        .join("\n")
    );
  };

  const sortedMeetings = (() => {
    if (!meetings) return [];
    
    let sorted = [...meetings];
    if (searchQuery) {
      const q = searchQuery.toLowerCase();
      sorted = sorted.filter(r => (r.title + " " + r.summary + " " + r.transcript).toLowerCase().includes(q));
    }
    return sorted.sort((a, b) => {
      return b.timestamp_ms - a.timestamp_ms;
    });
  })();

  const loadMeetings = () => getMeetings().then(setMeetings).catch(console.error);

  const setSpeakerMode = async (mode: string) => {
    const checked = mode === "local";
    setDownloadingDiar(true);
    try {
      if (checked) {
        const [seg, emb] = await Promise.all([
          isModelDownloaded("diar-segmentation"),
          isModelDownloaded("diar-embedding"),
        ]);
        if (!seg || !emb) {
          toast.info("Downloading speaker models (~44 MB)…");
          if (!seg) await downloadModel("diar-segmentation");
          if (!emb) await downloadModel("diar-embedding");
        }
      }
      const latest = await getSettings();
      const providerMode = mode === "provider" || mode === "diarized-json" ? mode : null;
      await updateSettings({
        ...latest,
        diarize_meetings: checked,
        meeting_provider_speakers: !!providerMode,
        meeting_diarized_json: providerMode === "diarized-json",
      });
      setDiarize(checked);
      setProviderSpeakerMode(providerMode);
    } catch (e) {
      toast.error(`Could not change speaker labels. ${String(e)}`);
    } finally { setDownloadingDiar(false); }
  };

  const transcribeRecording = async (id: string) => {
    setRetrying(true);
    setRetranscribingId(id);
    setProgress("");
    setPartial([]);
    try {
      await retryMeetingTranscription(id);
      setTranscribeTarget(null);
    } catch (error) {
      setRetranscribingId(null);
      toast.error(String(error));
    }
    finally { setRetrying(false); }
  };

  useEffect(() => {
    loadMeetings();
    getAsrConnection().then(setSpeechProvider).catch(console.error);
    getMeetingStartMs().then((ms) => {
      if (ms) {
        meetingStartRef.current = ms;
        setState("recording");
      }
    }).catch(console.error);
    getSettings()
      .then((s) => {
        setDiarize(s.diarize_meetings);
        setProviderSpeakerMode(s.meeting_provider_speakers ? (s.meeting_diarized_json ? "diarized-json" : "provider") : null);
        setMeetingEngine(s.meeting_engine_id);
      })
      .catch(console.error);

    const unlistenState = listen<string>("patter://meeting_state", (e) => {
      const s = e.payload;
      setProgress("");
      if (s.startsWith("error:") || s === "idle") {
        if (s.startsWith("error:")) toast.error(s.slice(6).trim());
        setState("idle");
        setPartial([]);
        setRegeneratingId(null);
        setRetranscribingId(null);
      } else {
        if (s === "recording") meetingStartRef.current = Date.now();
        setState(s as MeetingState);
      }
    });
    const unlistenUpdated = listen("patter://meetings_updated", loadMeetings);
    const unlistenWarnings = listen<string>("patter://meeting_warning", event => toast.warning(event.payload));
    const unlistenProgress = listen<string>("patter://meeting_progress", (e) => {
      setProgress(e.payload);
    });
    // [turnIndex, line] per event. Written by index, not appended: a duplicate
    // delivery then overwrites its own slot instead of doubling the transcript.
    const unlistenPartial = listen<[number, string]>("patter://meeting_partial", (e) => {
      const [index, line] = e.payload;
      setPartial((prev) => {
        const next = prev.slice();
        next[index] = line;
        return next;
      });
    });

    return () => {
      unlistenState.then((fn) => fn());
      unlistenUpdated.then((fn) => fn());
      unlistenWarnings.then((fn) => fn());
      unlistenProgress.then((fn) => fn());
      unlistenPartial.then((fn) => fn());
    };
  }, []);

  // Elapsed timer while recording — computed from the shared start timestamp
  // (not a naive per-tick counter) so it can't drift from the HUD's timer.
  useEffect(() => {
    if (state === "recording") {
      const tick = () => setElapsed(Math.floor((Date.now() - meetingStartRef.current) / 1000));
      tick();
      timerRef.current = setInterval(tick, 1000);
    } else if (timerRef.current) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
    return () => {
      if (timerRef.current) clearInterval(timerRef.current);
    };
  }, [state]);

  const handleStart = async () => {
    try {
      await startMeetingRecording();
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleStop = async (numSpeakers?: number) => {
    try {
      await stopMeetingRecording(numSpeakers);
    } catch (e) {
      toast.error(String(e));
      setState("idle");
    }
  };

  const handleStopClick = () => {
    if (diarize) {
      setSpeakerCountInput("");
      setSpeakerCountDialogOpen(true);
    } else {
      handleStop();
    }
  };

  const confirmSpeakerCount = () => {
    const value = speakerCountInput.trim();
    const count = Number(value);
    if (value && (!Number.isInteger(count) || count < 1 || count > 20)) {
      toast.error("Enter a whole number between 1 and 20");
      return;
    }
    setSpeakerCountDialogOpen(false);
    handleStop(value ? count : undefined);
  };

  const handleCancel = async () => {
    try {
      await cancelMeetingRecording();
      setState("idle");
      setProgress("");
      setPartial([]);
      setRetranscribingId(null);
      toast.info(state === "recording" ? "Recording discarded" : "Processing cancelled");
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleDelete = async (id: string) => {
    try {
      await deleteMeeting(id);
      setMeetings((m) => m?.filter((x) => x.id !== id) ?? null);
      setDeleteTarget(null);
    } catch (e) {
      toast.error("Failed to delete: " + e);
    }
  };

  const processing = state === "transcribing" || state === "summarizing" || !!retranscribingId;
  const retranscriptionStatus = progress || (state === "summarizing" ? "Generating notes…" : "Transcribing recording…");
  const speakerMode = meetingEngine === CUSTOM_ASR_ID && providerSpeakerMode ? providerSpeakerMode : diarize ? "local" : "off";

  const headerAction = retranscribingId ? undefined :
    state === "recording" ? (
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="destructive" className="rounded-full" onClick={handleStopClick}>
          <Square size={14} /> Stop &amp; Process
        </Button>
        <Button variant="ghost" onClick={handleCancel}>Discard recording</Button>
      </div>
    ) : processing ? (
      <div className="flex items-center gap-2 rounded-full border border-steel/20 bg-steel/5 px-3.5 py-2 text-[13px] text-foreground/80">
        <Loader2 size={14} className="animate-spin text-steelIce" />
        {progress || (state === "transcribing" ? "Transcribing…" : "Generating notes…")}
        <button
          onClick={handleCancel}
          className="text-muted-foreground/60 hover:text-destructive transition-colors -mr-1"
          title="Cancel processing and keep the recording"
        >
          <X size={14} />
        </button>
      </div>
    ) : (
      <Button className="rounded-full" onClick={handleStart}>
        <Mic size={15} /> Record Meeting
      </Button>
    );

  return (
    <div className="space-y-6 animate-in fade-in slide-in-from-bottom-4 duration-500 pb-10">
      <PageHeader
        title="Meetings"
        description="Record from your microphone, replay the audio, and review transcripts and notes."
        action={headerAction}
      />

      {state === "recording" && (
        <section aria-label="Meeting recording" className="surface-raised flex flex-wrap items-center justify-between gap-x-8 gap-y-4 rounded-xl border border-red-500/25 px-5 py-4">
          <div>
            <h2 className="flex items-center gap-2 text-sm font-medium">
              <span aria-hidden="true" className="size-2 shrink-0 rounded-full bg-red-500" />
              Recording meeting
            </h2>
            <time className="mt-1 block font-mono text-2xl leading-none tabular-nums">{formatElapsed(elapsed)}</time>
          </div>
          <div className="space-y-1">
            <p className="text-xs text-muted-foreground">Microphone input</p>
            <MeetingInputMeter />
          </div>
        </section>
      )}

      {meetings && meetings.length > 0 && (
        <div className="relative">
          <Search className="absolute left-3 top-1/2 -translate-y-1/2 text-muted-foreground" size={16} />
          <Input 
            placeholder="Search meetings..." 
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            className="pl-9 pr-9 bg-foreground/[0.02] border-border/50 focus-visible:ring-focusIce/50" 
          />
          
        </div>
      )}

      <div className="flex items-center justify-between surface-raised rounded-xl p-4">
        <div className="flex items-center gap-3">
          <SettingIcon icon={User} active={speakerMode !== "off"} />
          <div>
            <p className="text-[13px] font-medium text-foreground/90">Speaker labels</p>
            <p className="text-[11px] text-muted-foreground">
              {speakerMode === "diarized-json" ? "Request speaker IDs and timestamps from compatible servers such as oMLX."
                : speakerMode === "provider" ? "Use the speaker details returned by the provider."
                : speakerMode === "local" ? "Detect speakers on this device and transcribe each turn separately."
                  : "Transcribe with surrounding context and omit speaker labels."}
            </p>
          </div>
        </div>
        <Select value={speakerMode} disabled={downloadingDiar || savingEngine || state !== "idle"} onValueChange={setSpeakerMode}>
          <SelectTrigger aria-label="Speaker labels" className="w-48 shrink-0">
            {downloadingDiar ? <Loader2 size={16} className="animate-spin" /> : <SelectValue />}
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="off">Off</SelectItem>
            <SelectItem value="local">On-device</SelectItem>
            {meetingEngine === CUSTOM_ASR_ID && <>
              <SelectItem value="provider">From speech provider</SelectItem>
              <SelectItem value="diarized-json">Provider (diarized JSON)</SelectItem>
            </>}
          </SelectContent>
        </Select>
      </div>

      <div className="flex items-center justify-between surface-raised rounded-xl p-4">
        <div className="flex items-center gap-3">
          <SettingIcon icon={AudioLines} active={!!meetingEngine} />
          <div>
            <p className="text-[13px] font-medium text-foreground/90">Meeting speech model</p>
            <p className="text-[11px] text-muted-foreground">
              {meetingEngine === CUSTOM_ASR_ID
                ? "Sends meeting audio to the custom provider."
                : downloadedEngines.length ? "Transcribes meeting audio on this device."
                  : "Choose a speech model to transcribe. Patter can still save the recording."}
            </p>
          </div>
        </div>
        <Select
          value={meetingEngine ?? "same"}
          disabled={savingEngine || state !== "idle"}
          onValueChange={(val) => saveMeetingEngine(val === "same" ? null : val)}
        >
          <SelectTrigger aria-label="Meeting speech model" className="w-48 bg-background border-foreground/10 text-[13px] text-foreground/80 focus-visible:ring-focus truncate disabled:opacity-50">
            <SelectValue placeholder="Default local model" />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="same">Default local model</SelectItem>
            {(speechProvider || meetingEngine === CUSTOM_ASR_ID) &&
              <SelectItem value={CUSTOM_ASR_ID} disabled={!speechProvider}>{speechProvider ? `Custom · ${speechProvider.model}` : "Custom provider unavailable"}</SelectItem>}
            {meetingEngine && meetingEngine !== CUSTOM_ASR_ID && !downloadedEngines.includes(meetingEngine) &&
              <SelectItem value={meetingEngine} disabled>{MODEL_NAMES[meetingEngine] ?? meetingEngine} (unavailable)</SelectItem>}
            {downloadedEngines.map((id) => (
              <SelectItem key={id} value={id}>{MODEL_NAMES[id] ?? id}</SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>

      {onSpeechModels && (
        <Button variant="link" size="sm" className="-mt-3 px-1" onClick={onSpeechModels}>
          {speechProvider ? "Manage speech provider" : "Set up a custom speech provider"}
        </Button>
      )}

      {meetings !== null && meetings.length === 0 && state === "idle" && !processing && (
        <EmptyState
          icon={UsersIcon}
          voice
          title="No meetings yet"
          description="Start a recording when your meeting begins. Patter saves the audio and transcribes it when you stop."
        />
      )}

      <div className="flex flex-col gap-3">
        {processing && !regeneratingId && !retranscribingId && (
          <div className="group rounded-xl border border-border bg-foreground/[0.015] px-5 py-4">
            <div className="flex items-center justify-between gap-4">
              <div className="min-w-0 flex-1 space-y-2">
                <div className="h-4 w-1/3 rounded bg-foreground/[0.04] animate-pulse" />
                <div className="h-3 w-1/4 rounded bg-foreground/[0.02] animate-pulse" />
              </div>
              <div className="flex items-center gap-2 text-[13px] text-muted-foreground bg-foreground/[0.02] px-3 py-1.5 rounded-full border border-border shrink-0">
                <Loader2 size={13} className="animate-spin text-steelIce" />
                {progress || (state === "transcribing" ? "Transcribing…" : "Generating notes…")}
              </div>
            </div>
            <div className="mt-4 border-t border-border pt-4"><StageProgress steps={["Recorded", "Transcript", "Notes"]} current={state === "summarizing" ? 2 : 1} label="Meeting processing stages" /></div>
            {partial.length > 0 && (
              <div className="mt-4">
                {/* Turns that transcribed to nothing leave holes in the index. */}
                <TranscriptView text={partial.filter(Boolean).join("\n")} autoScroll />
              </div>
            )}
          </div>
        )}
        {sortedMeetings?.map((m) => {
          const expanded = expandedId === m.id;
          const retranscribing = retranscribingId === m.id;
          const hasNotes = m.summary || m.minutes.length > 0 || m.decisions.length > 0 || m.action_items.length > 0;
          return (
            <div
              key={m.id}
              className="group rounded-xl border border-border bg-foreground/[0.015] transition-colors hover:bg-foreground/[0.03]"
            >
              <button
                aria-expanded={expanded}
                onClick={() => setExpandedId(expanded ? null : m.id)}
                className="flex w-full items-center justify-between gap-4 px-5 py-4 text-left cursor-pointer"
              >
                <div className="min-w-0">
                  <p className="font-display text-lg font-semibold text-foreground truncate">{m.title}</p>
                  <p className="mt-0.5 text-[12px] text-muted-foreground">
                    {formatDate(m.timestamp_ms)} · {formatDuration(m.duration_seconds)}
                    {!hasNotes && " · transcript only"}
                  </p>
                  {retranscribing && !expanded && <span role="status" className="mt-1 inline-flex items-center gap-2 text-xs text-muted-foreground">
                    <Loader2 size={13} className="animate-spin text-steelIce" aria-hidden />
                    {retranscriptionStatus}
                  </span>}
                </div>
                <ChevronDown
                  size={16}
                  className={cn("shrink-0 text-muted-foreground transition-transform", expanded && "rotate-180")}
                />
              </button>

              {expanded && (
                <div className="meeting-document space-y-7 border-t border-border/60 px-5 py-6 sm:px-7">
                  {m.has_recording && <MeetingRecording key={m.id} id={m.id} player={player} />}
                  {regeneratingId === m.id ? (
                    <div className="space-y-6">
                      <div className="flex items-center gap-2 text-[13px] text-muted-foreground bg-foreground/[0.02] px-3 py-1.5 rounded-full border border-border w-fit">
                        <Loader2 size={13} className="animate-spin text-steelIce" />
                        {progress || "Generating notes…"}
                      </div>
                      <div className="space-y-3">
                        <div className="h-3 w-20 rounded bg-foreground/[0.06] animate-pulse" />
                        <div className="h-14 w-full rounded bg-foreground/[0.03] animate-pulse" />
                      </div>
                      <div className="space-y-3">
                        <div className="h-3 w-24 rounded bg-foreground/[0.06] animate-pulse" />
                        <div className="space-y-2">
                          <div className="h-4 w-3/4 rounded bg-foreground/[0.03] animate-pulse" />
                          <div className="h-4 w-1/2 rounded bg-foreground/[0.03] animate-pulse" />
                        </div>
                      </div>
                      <div className="space-y-3">
                        <div className="h-3 w-24 rounded bg-foreground/[0.06] animate-pulse" />
                        <div className="space-y-2">
                          <div className="h-4 w-2/3 rounded bg-foreground/[0.03] animate-pulse" />
                        </div>
                      </div>
                    </div>
                  ) : (
                    <>
                      {m.summary && (
                        <Section icon={AlignLeft} title="Summary">
                          <p className="meeting-summary">{m.summary}</p>
                        </Section>
                      )}
                      {m.minutes.length > 0 && (
                        <Section icon={ScrollText} title="Minutes">
                          <BulletList items={m.minutes} />
                        </Section>
                      )}
                  {m.decisions.length > 0 && (
                    <Section icon={Gavel} title="Decisions">
                      <BulletList items={m.decisions} />
                    </Section>
                  )}
                  {m.action_items.length > 0 && (
                    <Section icon={ListChecks} title="Action Items">
                      <ul className="space-y-1.5">
                        {m.action_items.map((item: string, i: number) => {
                          const isChecked = item.startsWith("[x] ");
                          const text = item.replace(/^\[[ x]\] /, "");
                          return (
                            <li
                              key={i}
                              className={cn(
                                "flex gap-2.5 text-[13px] leading-relaxed cursor-pointer transition-colors hover:text-foreground",
                                isChecked ? "text-muted-foreground line-through" : "text-foreground/85"
                              )}
                            >
                              <label className="flex flex-1 cursor-pointer gap-2.5"><input type="checkbox" aria-label={text} disabled={pendingActions.has(m.id)} checked={isChecked} onChange={() => void toggleActionItem(m, i)} className="meeting-action-check" />
                              <span className="flex-1">{text}</span></label>
                            </li>
                          );
                        })}
                      </ul>
                    </Section>
                  )}
                  {editingId === m.id ? (
                    <Section icon={MessagesSquare} title="Edit meeting">
                      <div className="space-y-4">
                        <input
                          value={editTitle}
                          onChange={(e) => setEditTitle(e.target.value)}
                          placeholder="Meeting title"
                          className="w-full bg-background border border-foreground/10 rounded-md text-[13px] font-medium px-3 py-2 focus:outline-none focus-visible:ring-focus text-foreground/90"
                        />
                        {speakerLabels(editTranscript).length > 0 && (
                          <div className="space-y-1.5">
                            <p className="text-[11px] text-muted-foreground">
                              Rename speakers (press Enter to apply everywhere):
                            </p>
                            <div className="flex flex-wrap gap-2">
                              {speakerLabels(editTranscript).map((label, i) => (
                                <input
                                  key={label}
                                  defaultValue={label}
                                  maxLength={40}
                                  aria-label={`Rename ${label}`}
                                  onKeyDown={(e) => {
                                    if (e.key === "Enter") renameSpeaker(label, e.currentTarget.value);
                                  }}
                                  onBlur={(e) => renameSpeaker(label, e.target.value)}
                                  className={cn(
                                    "w-32 bg-background border border-foreground/10 rounded-md text-[12px] font-medium px-2 py-1.5 focus:outline-none focus-visible:ring-focus",
                                    SPEAKER_COLORS[i % SPEAKER_COLORS.length]
                                  )}
                                />
                              ))}
                            </div>
                          </div>
                        )}
                        <textarea
                          value={editTranscript}
                          onChange={(e) => setEditTranscript(e.target.value)}
                          spellCheck={false}
                          className="w-full h-64 bg-background border border-foreground/10 rounded-md text-[12.5px] leading-relaxed font-sans px-3 py-2 focus:outline-none focus-visible:ring-focus text-foreground/80 resize-y"
                        />
                        <div className="flex justify-end gap-2">
                          <Button
                            variant="ghost"
                            size="sm"
                            className="text-muted-foreground"
                            onClick={() => setEditingId(null)}
                            disabled={savingEdit}
                          >
                            Cancel
                          </Button>
                          <Button size="sm" onClick={saveEdit} disabled={savingEdit}>
                            {savingEdit && <Loader2 size={13} className="animate-spin" />}
                            Save changes
                          </Button>
                        </div>
                      </div>
                    </Section>
                  ) : (
                    <Section icon={MessagesSquare} title="Transcript">
                      {retranscribing && <div className="space-y-3 rounded-lg border border-border p-3">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span role="status" className="inline-flex items-center gap-2 text-sm text-muted-foreground">
                            <Loader2 size={14} className="animate-spin text-steelIce" aria-hidden />
                            {retranscriptionStatus}
                          </span>
                          <Button variant="outline" size="sm" onClick={handleCancel} disabled={retrying}>Cancel processing</Button>
                        </div>
                        {partial.some(Boolean) && <div>
                          <p className="mb-1 text-xs text-muted-foreground">New transcript preview</p>
                          <TranscriptView text={partial.filter(Boolean).join("\n")} autoScroll />
                        </div>}
                      </div>}
                      {m.transcript.trim() ? <TranscriptView text={m.transcript} seek={m.has_recording ? seekRecording : undefined} />
                        : <div className="space-y-2">
                          <p className="text-sm text-muted-foreground">{retranscribing ? "Waiting for the transcript…" : "This meeting has no transcript."}</p>
                          {m.has_recording && state === "idle" && <Button size="sm" variant="outline" disabled={retrying || savingEngine} onClick={() => void transcribeRecording(m.id)}>
                            <RefreshCcw size={14} /> Transcribe recording
                          </Button>}
                        </div>}
                    </Section>
                  )}
                  {editingId !== m.id && (
                  <div className="flex flex-wrap justify-end gap-2">
                    {m.has_recording && !!m.transcript.trim() && <Button variant="ghost" size="sm"
                      disabled={state !== "idle" || retrying || savingEngine || downloadingDiar}
                      onClick={() => setTranscribeTarget(m)}>
                      <RefreshCcw size={14} /> Re-transcribe
                    </Button>}
                    <Button
                      variant="ghost"
                      size="sm"
                      className="text-muted-foreground"
                      disabled={processing}
                      onClick={() => startEdit(m)}
                    >
                      <Pencil size={14} /> Edit
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      className="text-muted-foreground hover:text-foreground"
                      onClick={() => {
                        setProgress("");
                        setRegeneratingId(m.id);
                        regenerateMeetingSummary(m.id).catch(e => {
                          toast.error(String(e));
                          setRegeneratingId(null);
                        });
                      }}
                      disabled={processing || !m.transcript.trim()}
                    >
                      <RefreshCcw size={14} /> Regenerate Notes
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      className="text-muted-foreground"
                      onClick={() => {
                        navigator.clipboard.writeText(toMarkdown(m));
                        toast.success("Meeting copied as Markdown");
                      }}
                    >
                      <ClipboardCopy size={14} /> Copy as Markdown
                    </Button>
                    <Button
                      variant="ghost"
                      size="sm"
                      className="text-muted-foreground hover:text-destructive hover:bg-destructive/10"
                      disabled={processing}
                      onClick={() => setDeleteTarget(m)}
                    >
                      <Trash2 size={14} /> Delete meeting
                    </Button>
                  </div>
                  )}
                  </>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>

      <Dialog open={!!deleteTarget} onOpenChange={open => { if (!open) setDeleteTarget(null); }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Delete this meeting?</DialogTitle>
            <DialogDescription>
              This removes {deleteTarget?.has_recording ? "the recording, transcript, and notes" : "the transcript and notes"} from Patter.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setDeleteTarget(null)}>Cancel</Button>
            <Button variant="destructive" onClick={() => { if (deleteTarget) void handleDelete(deleteTarget.id); }}>Delete meeting</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={!!transcribeTarget} onOpenChange={open => { if (!open && !retrying) setTranscribeTarget(null); }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Re-transcribe this recording?</DialogTitle>
            <DialogDescription>
              Patter will use your selected meeting speech model and replace the transcript after success. Your notes are kept. You can regenerate them after reviewing the new transcript.
              {meetingEngine === CUSTOM_ASR_ID && " Audio will be sent to your custom speech provider."}
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" disabled={retrying} onClick={() => setTranscribeTarget(null)}>Cancel</Button>
            <Button disabled={retrying} onClick={() => { if (transcribeTarget) void transcribeRecording(transcribeTarget.id); }}>Re-transcribe</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={speakerCountDialogOpen} onOpenChange={setSpeakerCountDialogOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>How many speakers?</DialogTitle>
            <DialogDescription>
              Helps speaker-label detection avoid over-splitting a single voice into multiple speakers. Leave blank to auto-detect.
            </DialogDescription>
          </DialogHeader>
          <input
            type="number"
            min={1}
            max={20}
            aria-label="Number of speakers"
            autoFocus
            value={speakerCountInput}
            onChange={(e) => setSpeakerCountInput(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && confirmSpeakerCount()}
            placeholder="Auto-detect"
            className="w-full bg-background border border-foreground/10 rounded-md text-[13px] px-3 py-2 focus:outline-none focus-visible:ring-focus text-foreground/90"
          />
          <DialogFooter>
            <Button variant="outline" onClick={confirmSpeakerCount}>
              {speakerCountInput ? "Continue" : "Skip — Auto-detect"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
