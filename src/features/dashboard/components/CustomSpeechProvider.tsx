import { useEffect, useState, type FormEvent } from "react";
import { AudioLines, Check, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { CUSTOM_ASR_ID, getAsrConnection, saveAsrConnection, setEngine, testAsrConnection, type ProviderConnection } from "@/lib/ipc";

export function CustomSpeechProvider({ active, disabled, onActivated, onMeetings }: {
  active: boolean;
  disabled?: boolean;
  onActivated: () => void;
  onMeetings?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [saved, setSaved] = useState<ProviderConnection | null>(null);
  const [baseUrl, setBaseUrl] = useState("");
  const [model, setModel] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [busy, setBusy] = useState<"save" | "test" | "activate" | null>(null);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const dirty = baseUrl !== (saved?.base_url ?? "") || model !== (saved?.model ?? "") || !!apiKey || clearKey;

  useEffect(() => {
    let cancelled = false;
    getAsrConnection().then(connection => {
      if (cancelled) return;
      setSaved(connection);
      setBaseUrl(connection?.base_url ?? "");
      setModel(connection?.model ?? "");
    }).catch(error => { if (!cancelled) setError(String(error)); })
      .finally(() => { if (!cancelled) setLoaded(true); });
    return () => { cancelled = true; };
  }, []);

  const run = async (operation: NonNullable<typeof busy>, action: () => Promise<void>) => {
    if (busy || disabled) return;
    setBusy(operation);
    setError("");
    setStatus("");
    try { await action(); }
    catch (failure) { setError(String(failure)); }
    finally { setBusy(null); }
  };

  const save = (event: FormEvent) => {
    event.preventDefault();
    void run("save", async () => {
      const connection = await saveAsrConnection(baseUrl, model, clearKey ? "" : apiKey, !clearKey);
      setSaved(connection);
      setBaseUrl(connection.base_url);
      setModel(connection.model);
      setApiKey("");
      setClearKey(false);
      setStatus("Connection saved");
    });
  };

  return (
    <section className="surface-raised rounded-xl" aria-label="Custom speech provider">
      <div className="flex flex-wrap items-center justify-between gap-3 p-4">
        <div className="flex min-w-0 items-start gap-3">
          <AudioLines size={19} className="mt-0.5 shrink-0 text-steelIce" aria-hidden />
          <div className="min-w-0">
            <h2 className="text-sm font-semibold">Custom speech provider</h2>
            <p className="mt-1 break-words text-xs text-muted-foreground">
              {saved ? saved.model : "Connect a hosted or self-hosted transcription model."}
              {active && <span className="ml-2 inline-flex items-center gap-1 text-success"><Check size={12} /> Active for dictation</span>}
            </p>
          </div>
        </div>
        <Button type="button" variant="outline" size="sm" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? "Close setup" : saved ? "Manage provider" : "Set up provider"}
        </Button>
      </div>

      {open && <form onSubmit={save} className="border-t border-border p-4">
        <fieldset disabled={!!busy || !loaded || disabled} className="min-w-0 space-y-4">
          <p className="text-xs leading-relaxed text-muted-foreground">Use an OpenAI-compatible audio transcriptions endpoint or the ElevenLabs Speech to Text API. When selected, Patter sends recorded audio to that endpoint. In Meetings, you can choose on-device or provider speaker labels.</p>
          <Button type="button" variant="outline" size="sm" onClick={() => {
            if (baseUrl !== "https://api.elevenlabs.io/v1/speech-to-text") {
              setApiKey("");
              setClearKey(false);
            }
            setBaseUrl("https://api.elevenlabs.io/v1/speech-to-text");
            setModel("scribe_v3");
            setStatus("");
          }}>Use ElevenLabs Scribe v3 settings</Button>
          <div className="grid gap-3 sm:grid-cols-2">
            <label className="space-y-1 text-sm">Base URL
              <Input type="url" value={baseUrl} onChange={event => { setBaseUrl(event.target.value); setStatus(""); }} placeholder="https://api.openai.com/v1" required />
            </label>
            <label className="space-y-1 text-sm">Speech model ID
              <Input value={model} onChange={event => { setModel(event.target.value); setStatus(""); }} placeholder="gpt-transcribe" required />
            </label>
          </div>
          <label className="block space-y-1 text-sm">Speech API key
            <Input type="password" autoComplete="off" value={apiKey} onChange={event => { setApiKey(event.target.value); setStatus(""); }} disabled={clearKey}
              placeholder={saved?.has_api_key ? "Key saved for the current URL" : "Optional for endpoints without authentication"} />
          </label>
          {saved?.has_api_key && baseUrl !== saved.base_url && <p className="text-xs text-muted-foreground">If you change endpoints, enter a key for the new one if it requires authentication.</p>}
          {saved?.has_api_key && <label className="flex items-center gap-2 text-xs">
            <input type="checkbox" checked={clearKey} onChange={event => { setClearKey(event.target.checked); setStatus(""); }} /> Remove saved key when saving
          </label>}
          <div className="flex flex-wrap gap-2">
            <Button type="submit" size="sm" disabled={!dirty}>{busy === "save" && <Loader2 size={14} className="animate-spin" />}Save connection</Button>
            <Button type="button" variant="outline" size="sm" disabled={!saved || dirty}
              onClick={() => void run("test", async () => { await testAsrConnection(); setStatus("Provider accepted the test audio"); })}>
              {busy === "test" && <Loader2 size={14} className="animate-spin" />}Test connection
            </Button>
            <Button type="button" variant="outline" size="sm" disabled={active || !saved || dirty}
              onClick={() => void run("activate", async () => { await setEngine(CUSTOM_ASR_ID); onActivated(); })}>
              {busy === "activate" && <Loader2 size={14} className="animate-spin" />}Use for dictation
            </Button>
            {onMeetings && saved && <Button type="button" variant="ghost" size="sm" onClick={onMeetings}>Meeting model settings</Button>}
          </div>
          <p className="text-xs text-muted-foreground">The connection test sends one second of synthetic silence.</p>
        </fieldset>
        {!loaded && <p role="status" className="mt-2 text-xs text-muted-foreground">Loading provider…</p>}
        {error && <p role="alert" className="mt-2 break-words text-sm text-destructive">{error}</p>}
        {status && <p role="status" className="mt-2 text-sm text-success">{status}</p>}
      </form>}
    </section>
  );
}
