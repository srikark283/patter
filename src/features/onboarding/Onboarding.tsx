import { CustomSpeechProvider } from "../dashboard/components/CustomSpeechProvider";
import { ShortcutKeys } from "../dashboard/components/ShortcutKeys";
import { useState, useEffect } from "react";
import { toast } from "sonner";
import { Check, Download, Loader2, Mic, Keyboard, ShieldCheck, Accessibility, AlertCircle, CheckCircle2 } from "lucide-react";
import {
  Settings,
  getSettings,
  updateSettings,
  downloadModel,
  setEngine,
  onDbUpdated,
  getPermissionStatus,
  PermissionStatus,
  openAccessibilitySettings,
  requestAccessibilityPermission,
  openInputMonitoringSettings,
  requestInputMonitoringPermission,
  openMicrophoneSettings,
  requestMicrophonePermission,
  ModelState,
  CUSTOM_ASR_ID,
} from "../../lib/ipc";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { cn } from "@/lib/utils";
import icon from "@/assets/logohq.png";

const RECOMMENDED_MODEL = "whisper-base";
const RECOMMENDED_MODEL_NAME = "Whisper Base";
const RECOMMENDED_MODEL_SIZE = "148 MB";

interface Props {
  modelStatus: Record<string, ModelState>;
  downloadingId: string | null;
  setDownloadingId: (id: string | null) => void;
  downloadProgress: number;
  activeEngine: string | null;
  setActiveEngine: (engine: string) => void;
  onModelDownloaded: () => void;
  onDone: () => void;
}

function OnboardingPermissionRow({
  icon: Icon,
  title,
  description,
  granted,
  onRequest,
  onOpen,
}: {
  icon: any;
  title: string;
  description: string;
  granted?: boolean;
  onRequest?: () => void;
  onOpen: () => void;
}) {
  return (
    <div className="flex items-center justify-between p-3 rounded-lg bg-foreground/4 border border-foreground/8">
      <div className="flex items-center gap-3">
        <div className={cn(
          "w-7 h-7 rounded-full flex items-center justify-center shrink-0 transition-colors",
          granted ? "bg-success/15 text-success" : "bg-warning/15 text-warning"
        )}>
          <Icon size={14} />
        </div>
        <div>
          <p className="text-[12px] font-medium text-foreground/90">{title}</p>
          <p className="text-[10.5px] text-muted-foreground">{description}</p>
        </div>
      </div>
      <div className="flex items-center gap-2 shrink-0">
        {granted ? (
          <span className="inline-flex items-center gap-1 text-[11px] text-success font-medium">
            <CheckCircle2 size={12} /> Granted
          </span>
        ) : (
          <span className="inline-flex items-center gap-1 text-[11px] text-warning font-medium">
            <AlertCircle size={12} /> Missing
          </span>
        )}
        {!granted && onRequest && (
          <button
            onClick={onRequest}
            className="text-[11px] px-2 py-1 rounded bg-steel/20 text-steelIce hover:bg-steel/30 font-medium transition-colors"
          >
            Grant
          </button>
        )}
        {!granted && (
          <button
            onClick={onOpen}
            className="text-[11px] text-muted-foreground hover:text-foreground transition-colors"
          >
            Settings
          </button>
        )}
      </div>
    </div>
  );
}

export function Onboarding({
  modelStatus,
  downloadingId,
  setDownloadingId,
  downloadProgress,
  activeEngine,
  setActiveEngine,
  onModelDownloaded,
  onDone,
}: Props) {
  const [step, setStep] = useState(0);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [permissions, setPermissions] = useState<PermissionStatus | null>(null);
  const [triedIt, setTriedIt] = useState(false);
  const [finishing, setFinishing] = useState(false);

  // Explicitly "complete": every state string is truthy, so a plain `some(Boolean)`
  // would count a missing or half-downloaded model as usable.
  const hasAnyModel = Object.values(modelStatus).some((s) => s === "complete");
  const downloading = downloadingId === RECOMMENDED_MODEL;

  const refreshPermissions = () => {
    getPermissionStatus().then(setPermissions).catch(console.error);
  };

  const handleRequestAll = async () => {
    if (!permissions?.microphone) {
      await requestMicrophonePermission();
    }
    if (!permissions?.input_monitoring) {
      await requestInputMonitoringPermission();
    }
    if (!permissions?.accessibility) {
      await requestAccessibilityPermission();
    }
    refreshPermissions();
  };

  useEffect(() => {
    getSettings().then(setSettings).catch(console.error);
    refreshPermissions();
    window.addEventListener("focus", refreshPermissions);
    return () => window.removeEventListener("focus", refreshPermissions);
  }, []);

  // Try-it detection: a new transcription lands in the DB while on the hotkey step.
  useEffect(() => {
    if (step !== 3) return;
    const unlisten = onDbUpdated(() => setTriedIt(true));
    return () => {
      unlisten.then((f) => f());
    };
  }, [step]);

  const handleDownload = async () => {
    setDownloadingId(RECOMMENDED_MODEL);
    try {
      await downloadModel(RECOMMENDED_MODEL);
      await setEngine(RECOMMENDED_MODEL);
      setActiveEngine(RECOMMENDED_MODEL);
      onModelDownloaded();
      toast.success(`${RECOMMENDED_MODEL_NAME} ready`);
    } catch (e) {
      console.error(e);
      toast.error(`Download failed: ${e}`);
    } finally {
      setDownloadingId(null);
    }
  };

  const handleFinish = async () => {
    setFinishing(true);
    try {
      const latest = await getSettings();
      await updateSettings({ ...latest, onboarding_done: true });
      onDone();
    } catch (e) {
      console.error(e);
      toast.error(`Failed to save: ${e}`);
      setFinishing(false);
    }
  };

  const hotkey = settings?.hotkey ?? "…";
  const modelReady = hasAnyModel || !!activeEngine;

  const steps = [
    {
      icon: ShieldCheck,
      title: "Welcome to Patter",
      body: (
        <>
          <p>
            Patter is local-first dictation: audio is captured, transcribed, and cleaned up
            entirely on your Mac. Nothing is ever uploaded.
          </p>
          <p className="mt-3">
            In the next step, we'll quickly set up your system permissions (Microphone, Input Monitoring, and Accessibility) so dictation works seamlessly.
          </p>
        </>
      ),
      cta: (
        <Button onClick={() => setStep(1)}>Setup Permissions</Button>
      ),
    },
    {
      icon: Keyboard,
      title: "System Permissions",
      body: (
        <div className="space-y-2.5 my-1">
          <p className="text-[12px] text-muted-foreground mb-3">
            Patter needs system permissions to capture dictation, register your global hotkey, and type into active apps.
          </p>
          <OnboardingPermissionRow
            icon={Mic}
            title="Microphone Access"
            description="Captures dictation and meeting audio"
            granted={permissions?.microphone}
            onRequest={() => requestMicrophonePermission().then(() => refreshPermissions())}
            onOpen={openMicrophoneSettings}
          />
          <OnboardingPermissionRow
            icon={Keyboard}
            title="Input Monitoring"
            description="Registers global hotkey shortcut anywhere"
            granted={permissions?.input_monitoring}
            onRequest={() => requestInputMonitoringPermission().then(() => refreshPermissions())}
            onOpen={openInputMonitoringSettings}
          />
          <OnboardingPermissionRow
            icon={Accessibility}
            title="Accessibility"
            description="Types/pastes finished text at cursor"
            granted={permissions?.accessibility}
            onRequest={() => requestAccessibilityPermission().then(() => refreshPermissions())}
            onOpen={openAccessibilitySettings}
          />
        </div>
      ),
      cta: (
        <div className="flex gap-2">
          {(!permissions?.microphone || !permissions?.input_monitoring || !permissions?.accessibility) && (
            <Button variant="outline" onClick={handleRequestAll}>
              Grant All
            </Button>
          )}
          <Button onClick={() => setStep(2)}>Continue</Button>
        </div>
      ),
    },
    {
      icon: Download,
      title: "Get a speech model",
      body: modelReady ? (
        <p>
          {activeEngine === CUSTOM_ASR_ID ? "Your custom speech provider is selected for dictation." : "A local speech model is available."} You can manage models anytime in Speech Models.
        </p>
      ) : (
        <>
          <p>
            Download <span className="font-medium text-foreground">{RECOMMENDED_MODEL_NAME}</span> ({RECOMMENDED_MODEL_SIZE})
            to transcribe on this device, or use your own speech provider.
          </p>
          <div className="mt-4 text-foreground">
            <CustomSpeechProvider active={false} disabled={downloading} onActivated={() => setActiveEngine(CUSTOM_ASR_ID)} />
          </div>
          {downloading && (
            <div className="mt-4">
              <Progress value={downloadProgress} />
              <p className="mt-2 text-[11px] text-muted-foreground tabular-nums">
                {downloadProgress.toFixed(0)}%
              </p>
            </div>
          )}
        </>
      ),
      cta: modelReady ? (
        <Button onClick={() => setStep(3)}>Continue</Button>
      ) : downloading ? (
        <Button disabled>
          <Loader2 size={14} className="animate-spin" /> Downloading…
        </Button>
      ) : (
        <div className="flex gap-2">
          <Button onClick={handleDownload}>
            <Download size={14} /> Download {RECOMMENDED_MODEL_NAME}
          </Button>
          <Button variant="ghost" className="text-muted-foreground" onClick={() => setStep(3)}>
            Skip
          </Button>
        </div>
      ),
    },
    {
      icon: Keyboard,
      title: "Try it",
      body: (
        <>
          <p>
            Press{" "}
            <ShortcutKeys combo={hotkey} />{" "}
            in any app, speak, and Patter types what you said right where your cursor is.
          </p>
          <div
            className={cn(
              "mt-4 flex items-center gap-2 text-[12px]",
              triedIt ? "text-success" : "text-muted-foreground"
            )}
          >
            {triedIt ? (
              <>
                <Check size={14} /> Nice — your first dictation landed. It's in History.
              </>
            ) : (
              <>
                <Mic size={14} /> Waiting for your first dictation… (or finish and try later)
              </>
            )}
          </div>
        </>
      ),
      cta: (
        <Button onClick={handleFinish} disabled={finishing}>
          {finishing && <Loader2 size={14} className="animate-spin" />}
          {triedIt ? "Finish" : "Finish anyway"}
        </Button>
      ),
    },
  ];

  const current = steps[step];
  const Icon = current.icon;

  return (
    <div className="absolute inset-0 z-100 flex items-center justify-center bg-background">
      <div className="pointer-events-none absolute inset-0">
        <div className="absolute -top-64 left-1/2 -translate-x-1/2 w-240 h-128 rounded-full bg-steel/[0.07] blur-[140px]" />
        <div className="absolute inset-0 bg-noise opacity-[0.025]" />
      </div>

      <div className="relative max-h-[95vh] w-[520px] max-w-[90vw] overflow-y-auto p-1">
        <div className="flex items-center gap-3 mb-8">
          <img src={icon} alt="Patter" className="w-10 h-10" />
          <h1 className="font-display text-[28px] font-semibold tracking-[1px]">Patter</h1>
        </div>

        <div className="surface-raised rounded-xl p-6">
          <div className="flex items-center gap-3 mb-4">
            <div className="w-8 h-8 shrink-0 rounded-full flex items-center justify-center bg-accent-strong text-accent-foreground">
              <Icon size={15} />
            </div>
            <h2 className="text-[16px] font-medium text-foreground/90">{current.title}</h2>
          </div>
          <div className="text-[12.5px] leading-relaxed text-muted-foreground">{current.body}</div>
          <div className="mt-6 flex items-center justify-between">
            <div className="flex gap-1.5">
              {steps.map((_, i) => (
                <span
                  key={i}
                  className={cn(
                    "w-1.5 h-1.5 rounded-full transition-colors",
                    i === step ? "bg-steelIce" : "bg-foreground/15"
                  )}
                />
              ))}
            </div>
            {current.cta}
          </div>
        </div>
      </div>
    </div>
  );
}
