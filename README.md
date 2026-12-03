# Patter

Local-first, context-aware dictation for macOS and Windows. Speak naturally — Patter transcribes, cleans up, and pastes the text into whatever app you're using. Transcription, cleanup, meeting notes, and memory run locally by default. Desktop users can opt into their own speech or LLM providers.

## Features

### Dictation
- **On-device transcription** — Whisper (OpenAI) and Parakeet (Nvidia), Metal/GPU-accelerated. Six models from 78 MB to 1.6 GB; pick fast or accurate per your hardware.
- **AI cleanup** — Built-in Patter models on Apple Silicon, local Ollama, or an optional OpenAI-compatible LLM clean up dictation before the text is typed. Silence and noise trimmed by on-device VAD (Silero) first.
- **App-aware profiles** — Patter knows which app is frontmost and applies per-app cleanup rules (casual for Slack, technical-content preservation for code editors, formal for Mail, and so on).
- **Push-to-talk or toggle** — hold the hotkey to record and release to transcribe, or press once to start/stop. Works with modifier-only keys (e.g. right Option) or full combos.
- **Two output modes** — instant paste (clipboard + simulated paste) or simulated typing (keystroke-by-keystroke, for remote desktops).
- **Command mode** — select text anywhere, then either press a separate hotkey or just open your normal dictation with a trigger phrase ("Patter, make this formal"), and say what to do with it ("make this formal", "turn this into bullet points", "make this idiomatic"). The local model rewrites the selection in place. With nothing selected, it writes what you asked for instead.

### Meetings
- Record a meeting from your microphone. Stop to save the audio locally and generate a transcript. Use Ollama or a custom LLM to generate minutes, decisions, and action items.
- Optional speaker diarization ("Speaker 1: ...") via on-device models.
- Independent, customizable hotkey to start/stop meeting recording — separate from the dictation hotkey.
- Discard an active capture or cancel processing and keep the stopped recording. Expand a saved meeting to listen, jump to speaker timestamps, or export a WAV. JSON backups include meeting text. Export WAV files separately.
- Meeting audio is streamed to disk during capture (not held in RAM), so long meetings don't balloon memory.

### Personalization
- **Personal memory** — teach Patter facts about you, your projects, and your jargon; it uses them (via local embeddings) to get names and terms right.
- **Dictionary** — a custom vocabulary list for names, acronyms, and slang. Spelling corrections run before cleanup and again on the final result with either Patter models or Ollama. Whisper also receives vocabulary hints, and Ollama receives the terms as cleanup context. Corrections still work with cleanup off.
- **Learns from your edits** — correct a transcript in History and Patter offers to remember the preferred spelling and the misheard variants. Approved variants become exact word or phrase replacements across speech models, with or without cleanup. Click a Dictionary term to edit its spelling and corrections. It proposes, never adds on its own.
- **Voice macros** — say a short trigger phrase, get a whole block of text expanded automatically (addresses, sign-offs, boilerplate).

### Interface
- **HUD** — a small floating pill shows live status (listening, transcribing, cleaning up) with a waveform visualizer, and appears on whichever monitor your cursor is on.
- **History** — every dictation is saved, searchable, and editable. Favorite transcripts, filter by app or date, and use arrow keys to browse, Enter to edit, and Command/Ctrl+Enter to save.
- **Readiness** — Home shows your microphone, speech model, cleanup availability, shortcut, and permission issues with direct setup actions.
- **Transcript recovery** — known output failures and clipboard fallbacks remain available on Home and in the Transcripts recovery filter until marked handled. Copy saved text into the intended app. Output dispatch confirms that the OS accepted the action, not that the target app inserted the text.
- **Dashboard** — words dictated, time saved, and other stats, all computed and stored locally.
- **Permissions tracker** — a Preferences page showing the live status of Accessibility, Input Monitoring, and Microphone access, with one-click links to the right System Settings pane.

### System
- Cross-platform: macOS 11+ (Apple Silicon) and Windows 10+ (x64).
- Auto-update checks on launch and periodically while running, with a native OS notification when a new version is available — install happens only when you approve it.
- Launch at login, configurable HUD position, optional UI sounds.

## Installation

The script installers require [Minisign](https://jedisct1.github.io/minisign/) and verify the release artifact against Patter's pinned updater public key before installation. On macOS, install the verifier with `brew install minisign`.

**macOS:**

```bash
curl -fsSL https://raw.githubusercontent.com/srikark283/patter/main/install.sh | sh
```

**Windows:**

```powershell
irm https://raw.githubusercontent.com/srikark283/patter/main/install.ps1 | iex
```

**Or grab a release directly:** download the `.dmg` (macOS) or `.msi`/`.exe` (Windows) from the [latest release](https://github.com/srikark283/patter/releases/latest).

Current macOS releases use self-signing and are not Developer ID notarized; Windows releases are not Authenticode-signed. OS trust prompts may therefore appear for direct downloads. Artifact signature verification and OS publisher identity are separate checks.

Onboarding walks you through mic permission, Accessibility (needed for automatic pasting on macOS), a starting speech model, and your hotkey.

## How it works

1. Press your hotkey (anywhere on the desktop) and speak.
2. Release (or press again): Your selected speech model transcribes the audio, then your selected cleanup model polishes the text. Ollama can also use your memory and the active app's profile.
3. Finished text lands at your cursor. Every dictation is saved to History, editable and searchable.

Meetings record from the selected microphone. Patter transcribes locally by default and supports optional speaker detection. Meeting notes use the selected notes provider.

To use your own speech-to-text model, open **Speech Models → Set up provider**. Enter an OpenAI-compatible Audio Transcriptions base URL, the speech model ID, and an API key if required. For ElevenLabs, choose **Use ElevenLabs Scribe v3 settings** and enter an ElevenLabs API key with Speech to Text access. **Test connection** sends one second of synthetic silence. Choose **Use for dictation** to activate it for dictation, or choose the provider separately under **Meetings → Meeting speech model**. The custom provider receives audio. Meeting audio is saved on-device. Under **Speaker labels**, choose **From speech provider** for models that return structured speaker turns, such as VibeVoice, or **On-device** to label speakers before transcription. Choose **Re-transcribe** on a saved meeting to try the current meeting model on the same audio. Existing notes are kept. For oMLX with a supported model such as VibeVoice, choose **Provider (diarized JSON)** to request speaker IDs and timestamps explicitly.

To use your own LLM, open **Intelligence → Custom LLM**, enter the OpenAI-compatible base URL and model ID, and save the connection with a key if the endpoint requires one. Enable it separately for dictation cleanup or meeting notes. Those LLM features send text to the configured endpoint. Credentials are saved in Patter’s private app-data directory and are excluded from JSON exports.

## Development

Built with Rust, Tauri (v2), React, and Tailwind CSS.

### Prerequisites

- Rust toolchain: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`
- Node.js (v18+)
- macOS: full Xcode (Swift 6.2+) and its Metal toolchain for the bundled MLX helper (`xcodebuild -downloadComponent MetalToolchain`)
- Windows: the Visual Studio Build Tools (C++ workload) and WebView2 runtime

### Running Locally

```bash
npm install
npm run tauri dev
```

### Cleanup experiments

The [custom cleanup model experiment](training/cleanup/README.md) defines the first
fine-tuning milestone, behavior contract, and reviewed dataset preparation.

See [the cleanup evaluation suite](evals/cleanup/README.md) for repeatable quality
and latency comparisons, per-request Ollama counters, and optional local MLflow
tracking backed by SQLite.

### Dictation latency baseline

Run `npm run tauri dev` and look for `[timing]` in the terminal after a
successful dictation. Each line includes a session ID and these durations:

- `capture`: stop-handler entry through audio snapshot and worker scheduling.
- `prepare`: mono conversion, resampling, optional filtering, and settings snapshot.
- `vad`: silence trimming, including model preparation if needed.
- `transcribe`: speech recognition, including waiting for the engine lock.
- `memory`: embedding and memory retrieval (zero when skipped).
- `cleanup_first_text_ms`: time from cleanup start to first nonempty visible text,
  before HUD throttling (`None` if none arrives); this is part of `cleanup`.
- `cleanup`: the complete LLM rewrite, including a failed attempt before fallback.
- `output_dispatch`: output permission check and clipboard/keystroke scheduling.
- `total`: stop-handler entry through output dispatch, before history persistence.

`total` includes miscellaneous processing between stages, so the listed durations
need not sum to it. Output dispatch does not confirm that the target app has
inserted the text. `audio_seconds` is the processed audio length after trimming.
Command mode, cancellation, and empty/error recordings do not emit this baseline.

For a useful comparison, keep the speech model and microphone fixed, use the
same roughly 5-, 15-, and 30-second phrases, and collect at least 20 samples per
configuration. Compare cleanup off, cleanup on without memories, and cleanup on
with memories. Record the first run after launch separately from subsequent warm
runs. For each group, sort `total` and compare the median (p50) and the value at
rank `ceil(0.95 * sample_count)` (p95); inspect the individual stages to explain
the difference. Note hardware, selected models, whisper mode, and silence trimming.

### Architecture

- **Core**: Rust (Tauri) for audio capture (`cpal`), global hotkeys and keyboard/accessibility APIs (a local `rdev` fork plus `enigo`), and local transcription (`whisper-rs`, `sherpa-onnx` for Parakeet and diarization).
- **Frontend**: React + Vite + Tailwind for the dashboard and the floating HUD, communicating with the Rust backend over Tauri's IPC.
- **LLM pipeline**: built-in MLX Patter models for English dictation cleanup on Apple Silicon; Ollama for general cleanup, meeting summaries, commands, and memory embeddings. OpenAI-compatible chat completions are optional for cleanup and meeting notes.

### Built-in cleanup (Apple Silicon)

Choose **Intelligence → Dictation → patter-1-nano or patter-1-mini**.
Both accept app-profile instructions for English cleanup on Apple Silicon with
macOS 14 or newer. Cleanup also runs in code editors and terminals; app-profile instructions guide formatting and preservation of technical content. Personal memory,
voice commands and embeddings use Ollama. Meeting notes can use Ollama or the custom LLM.

Nano downloads pinned, checksum-verified weights. Mini downloads its pinned 4-bit MLX release from GitHub. See
[native integration](native/patter-intelligence/MINI.md) for setup and release details.
Installation loads the model before changing cleanup settings. Failed setup
keeps the previous configuration. Once installed, inference works offline.

Both models split transcripts into conservative 256-token chunks and preserve
the original transcript if cleanup fails, is cancelled, or is truncated. Preview
results under **Try your text**. Input is limited to 128 KB. Nano uses its Gemma
user-turn training contract; mini uses Qwen system/user messages.

Retired model selections migrate to nano with built-in cleanup disabled until
setup is completed. Ollama selections and unrelated preferences are preserved.

Build the shared Patter helper with full Xcode and the Metal toolchain:

```bash
xcodebuild -downloadComponent MetalToolchain
npm run build:intelligence
```

patter-1-nano can receive compatible weights-only updates through a shared channel at
`https://raw.githubusercontent.com/srikark283/patter/model-channel/models/patter-1-nano/stable.json`.
Opening patter-1-nano settings checks for an update. **Update** downloads the advertised
immutable release, verifies every file, probes the model, and atomically changes
the active manifest. The previous version remains available through **Restore**,
including offline. A failed download or probe keeps the working version. In-flight
cleanup and model activation are serialized, and the worker reloads when the model
path changes. The bundled v1 manifest remains an offline/bootstrap fallback.

Deploy from the sibling `patter-model` project with one command:

```bash
uv run patter deploy --name YOUR_TRAINED_MODEL_NAME
```

This fuses the checkpoint, builds matching MLX/GGUF exports, verifies both
runtimes, publishes immutable content-versioned assets and promotes the shared
channel. `uv run patter deploy` selects and exports the newest completed patter-1-nano
checkpoint automatically; `--source`/`--bf16` select explicit existing exports,
and `--prepare-only` verifies without publishing. To roll the server channel back,
run `uv run patter promote-model patter-1-nano-RELEASE_HASH`. See `patter-model/README.md`
for prerequisites and protocol details. No per-app manifest edits are needed for
subsequent compatible weight updates. Devices need the channel-capable app once;
architecture or prompt-contract changes still require a new runtime/app release.

The legacy `scripts/prepare-flash-release.py` remains available for verifying the
bundled v1 fallback. Model weights stay outside Git and app installers. GitHub
model prereleases do not change the stable app updater. The current smoke checks
verify loadability and basic preservation, not broad cleanup quality.

`tauri dev` builds the helper automatically (`npm run build:intelligence` builds it alone).
`tauri build` packages the helper, Metal library, Swift compatibility libraries,
and license notices. Model weights are downloaded inside the app. Revisions and
checksums are recorded in `native/patter-intelligence/model.json`;
Swift dependencies are locked in `native/patter-intelligence/Package.resolved`.

The helper builds MLX with `MLX_METAL_NO_NAX` so it uses standard Metal GPU
kernels on both physical and virtualized Macs. This avoids unsupported
cooperative-tensor kernels on CI runners; the hardware smoke test remains enabled.

The model-free chunking regression check:

```bash
xcrun swiftc native/patter-intelligence/Sources/PatterIntelligence/TranscriptChunks.swift native/patter-intelligence/Tests/ChunkingCheck.swift -o /tmp/patter-chunk-check
/tmp/patter-chunk-check
```

Hardware smoke tests for each Patter model live under `built_in::tests`.
Mini requires `PATTER_MINI_SOURCE`; nano can download its pinned release.
Model notices and linked Swift dependency licenses are bundled with the helper.

`patter-1-nano` is the canonical model identity in settings, releases, and caches.
The v2 channel lives at `models/patter-1-nano/stable.json` on `model-channel`.
Each release has an immutable `patter-1-nano-<hash>` version, with separate
`mlx-4bit` and `gguf-q4_k_m` variant IDs. A future `patter-1-mini` is a separate
model, with its own channel, selection, and cache. Runtime support must exist
before a new model can be offered by an app. Historical Flash descriptors and
settings are accepted only for migration and offline rollback; new deployments
use Nano names throughout.
