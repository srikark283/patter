#!/usr/bin/env python3
"""Compare diarized transcripts on the same recordings. Python 3.10+ and curl, with no Python packages."""

import argparse
from collections import Counter, defaultdict
from dataclasses import asdict, dataclass
from getpass import getpass
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.parse
import wave


VIBEVOICE_MODELS = (
    "mlx-community/VibeVoice-ASR-8bit",
    "mlx-community/VibeVoice-ASR-bf16",
)
SCRIBE_URL = "https://api.elevenlabs.io/v1/speech-to-text"


@dataclass(frozen=True)
class Turn:
    start: float
    end: float
    speaker: str
    text: str


def omlx_endpoint(base):
    url = urllib.parse.urlsplit(base if "://" in base else f"https://{base}")
    loopback = url.hostname in {"127.0.0.1", "localhost", "::1"}
    if not url.hostname or (url.scheme != "https" and not (url.scheme == "http" and loopback)):
        raise ValueError("Use HTTPS for oMLX, or HTTP on localhost")
    if url.username or url.password or url.query or url.fragment:
        raise ValueError("Use an oMLX URL without credentials, query parameters, or a fragment")
    path = url.path.rstrip("/")
    if not path.endswith("/audio/transcriptions"):
        if not path.endswith("/v1"):
            path += "/v1"
        path += "/audio/transcriptions"
    return url._replace(path=path).geturl()


def curl_response(url, headers, timeout, options):
    # Read credential headers from stdin and keep redirects disabled.
    command = [
        "curl", "--disable", "--silent", "--show-error", "--max-time", str(timeout),
        "--globoff", "--write-out", "\\n%{http_code}", "--header", "@-",
        *options, "--url", url,
    ]
    header_input = "".join(f"{name}: {value}\n" for name, value in headers.items())
    response = subprocess.run(command, input=header_input.encode(), capture_output=True)
    if response.returncode:
        hint = "request timed out" if response.returncode == 28 else f"curl failed with exit code {response.returncode}"
        raise OSError(hint)
    body, marker, code = response.stdout.rpartition(b"\n")
    if not marker or not code.isdigit():
        raise ValueError("curl did not return an HTTP status")
    return body, int(code)


def request_transcription(url, headers, fields, wav_path, timeout):
    options = []
    for name, value in fields.items():
        options.extend(("--form-string", f"{name}={value}"))
    source = str(wav_path.resolve()).replace("\\", "\\\\").replace('"', '\\"')
    options.extend(("--form", f'file=@"{source}";filename=meeting.wav;type=audio/wav'))
    started = time.monotonic()
    body, status = curl_response(url, headers, timeout, options)
    if not 200 <= status < 300:
        hint = {
            400: "check that the model supports diarized JSON",
            401: "enter the oMLX or ElevenLabs API key for this endpoint",
            403: "check the API key and reverse proxy access rules",
            404: "check the endpoint and installed model ID",
            413: "the server rejected the upload size",
            422: "the provider rejected the transcription parameters",
            429: "rate limited",
        }.get(status, "see the provider logs")
        if status == 500 and (b"OutOfMemory" in body or b"Insufficient Memory" in body):
            hint = "Metal ran out of memory during transcription"
        raise OSError(f"HTTP {status}, {hint}")
    return json.loads(body), time.monotonic() - started


def make_room(endpoint, headers, current, models):
    api = endpoint.removesuffix("/audio/transcriptions")
    status_url = f"{api}/models/status"

    def model_status():
        body, status = curl_response(status_url, headers, 15, [])
        if status != 200:
            raise OSError(f"model status returned HTTP {status}")
        return json.loads(body)["models"]

    def resolve(model, entries):
        exact = [entry for entry in entries if model in (
            entry.get("id"), entry.get("model_alias"), entry.get("source_repo_id"),
        )]
        if not exact and "/" in model:
            exact = [entry for entry in entries if entry.get("id") == model.rsplit("/", 1)[-1]]
        if len(exact) != 1:
            raise ValueError(f"could not resolve {model} to one oMLX model")
        return exact[0]

    entries = model_status()
    current_entry = resolve(current, entries)
    pending = set()
    for model in models:
        if model == current:
            continue
        entry = resolve(model, entries)
        model_id = entry.get("source_model_id") or entry["id"]
        if model_id == (current_entry.get("source_model_id") or current_entry["id"]):
            continue
        if not entry.get("loaded") and not entry.get("is_loading"):
            continue
        print(f"  Unloading {model_id} …", flush=True)
        encoded = urllib.parse.quote(model_id, safe="")
        body, status = curl_response(f"{api}/models/{encoded}/unload", headers, 30, ["--request", "POST"])
        if status == 400 and b"Model not loaded" in body:
            continue
        if status not in (200, 202):
            raise OSError(f"unload for {model_id} returned HTTP {status}")
        pending.add(model_id)

    deadline = time.monotonic() + 30
    while pending:
        entries = model_status()
        active = {entry["id"] for entry in entries if entry.get("loaded") or entry.get("is_loading")}
        pending &= active
        if pending:
            if time.monotonic() >= deadline:
                raise OSError("timed out waiting for oMLX to release the previous model")
            time.sleep(1)


def scribe_segments(words):
    turns = []
    for item in words:
        if item.get("type") != "word" or item.get("speaker_id") is None:
            continue
        speaker = str(item["speaker_id"])
        start, end = item.get("start"), item.get("end")
        if not isinstance(start, (float, int)) or not isinstance(end, (float, int)):
            continue
        # A short pause within a turn is normal. Longer gaps stay separate.
        if turns and turns[-1]["speaker"] == speaker and start - turns[-1]["end"] <= 0.5:
            turns[-1]["end"] = max(turns[-1]["end"], end)
            turns[-1]["text"] += " " + item.get("text", "")
        else:
            turns.append(dict(start=start, end=end, speaker=speaker, text=item.get("text", "")))
    return turns


def normalize(payload, duration):
    if isinstance(payload, list):
        segments = payload
    elif payload.get("words"):
        segments = scribe_segments(payload["words"])
    else:
        segments = payload.get("segments")
        if not segments:
            text = payload.get("text", "")
            text = text.strip().removeprefix("```json").removeprefix("```").removesuffix("```")
            try:
                segments = json.loads(text)
            except json.JSONDecodeError:
                segments = []
    if not isinstance(segments, list):
        raise ValueError("Expected an array of timed speaker segments")
    turns = []
    for segment in segments:
        speaker = segment.get("speaker", segment.get("speaker_id", segment.get("Speaker")))
        text = segment.get("text", segment.get("Content", "")).strip()
        if speaker is None or text.casefold() == "[silence]":
            continue
        start = float(segment.get("start", segment.get("Start")))
        end = float(segment.get("end", segment.get("End")))
        if not (math.isfinite(start) and math.isfinite(end)):
            continue
        start, end = max(0.0, start), min(duration, end)
        if end > start:
            turns.append(Turn(start, end, str(speaker), text))
    if not turns:
        raise ValueError("The response contains no usable timed speaker turns")
    return sorted(turns, key=lambda turn: turn.start)


def timeline(reference, predicted):
    events = defaultdict(list)
    for track, turns in enumerate((reference, predicted)):
        for turn in turns:
            events[turn.start].append((track, turn.speaker, 1))
            events[turn.end].append((track, turn.speaker, -1))
    live = (Counter(), Counter())
    previous = 0.0
    for instant, updates in sorted(events.items()):
        if instant > previous:
            yield instant - previous, set(live[0]), set(live[1])
        for track, speaker, change in updates:
            live[track][speaker] += change
            if live[track][speaker] == 0:
                del live[track][speaker]
        previous = instant


def best_mapping(overlaps, originals, candidates):
    """Maximum-overlap one-to-one speaker mapping using Hungarian assignment."""
    size = max(len(originals), len(candidates))
    costs = [
        [-overlaps.get((a, b), 0.0) for b in candidates + [None] * (size - len(candidates))]
        for a in originals + [None] * (size - len(originals))
    ]
    row_cost = [0.0] * (size + 1)
    column_cost = row_cost.copy()
    row_at = [0] * (size + 1)
    predecessor = row_at.copy()
    for row in range(1, size + 1):
        row_at[0] = row
        column = 0
        best = [math.inf] * (size + 1)
        used = [False] * (size + 1)
        while True:
            used[column] = True
            current = row_at[column]
            delta, next_column = math.inf, 0
            for other in range(1, size + 1):
                if used[other]:
                    continue
                cost = costs[current - 1][other - 1] - row_cost[current] - column_cost[other]
                if cost < best[other]:
                    best[other], predecessor[other] = cost, column
                if best[other] < delta:
                    delta, next_column = best[other], other
            for other in range(size + 1):
                if used[other]:
                    row_cost[row_at[other]] += delta
                    column_cost[other] -= delta
                else:
                    best[other] -= delta
            column = next_column
            if row_at[column] == 0:
                break
        while column:
            previous = predecessor[column]
            row_at[column] = row_at[previous]
            column = previous
    return {
        speaker: originals[row_at[column] - 1]
        for column, speaker in enumerate(candidates, 1)
        if 1 <= row_at[column] <= len(originals)
    }


def disagreement(reference, predicted):
    intervals = list(timeline(reference, predicted))
    overlaps = defaultdict(float)
    for duration, actual, detected in intervals:
        for a in actual:
            for b in detected:
                overlaps[a, b] += duration
    mapping = best_mapping(
        overlaps, sorted({turn.speaker for turn in reference}),
        sorted({turn.speaker for turn in predicted}),
    )
    total = missed = extra = confused = instant = 0.0
    mismatches = []
    for duration, actual, detected in intervals:
        common = len(actual.intersection(mapping.get(speaker) for speaker in detected))
        total += duration * len(actual)
        missed += duration * max(0, len(actual) - len(detected))
        extra += duration * max(0, len(detected) - len(actual))
        confused += duration * (min(len(actual), len(detected)) - common)
        end = instant + duration
        if common != max(len(actual), len(detected)):
            if mismatches and math.isclose(mismatches[-1][1], instant, abs_tol=1e-9):
                mismatches[-1] = (mismatches[-1][0], end)
            else:
                mismatches.append((instant, end))
        instant = end
    largest = sorted(mismatches, key=lambda span: span[1] - span[0], reverse=True)[:3]
    return total, missed, extra, confused, largest


def clock(seconds):
    hours, remainder = divmod(seconds, 3600)
    minutes, seconds = divmod(remainder, 60)
    return f"{int(hours):02d}:{int(minutes):02d}:{seconds:06.3f}"


def transcript_text(turns):
    return "".join(
        f"[{clock(turn.start)}–{clock(turn.end)}] Speaker {turn.speaker}: {turn.text}\n"
        for turn in turns
    )


def wav_duration(path):
    with wave.open(str(path), "rb") as wav:
        return wav.getnframes() / wav.getframerate()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wav", type=Path, nargs="+", help="paths to the PCM WAV recordings")
    parser.add_argument("--omlx", default=os.getenv("OMLX_URL", "https://omlx.kinvoi.com/v1"), help="oMLX base URL")
    parser.add_argument("--model", action="append", help="oMLX model ID, repeat for multiple models")
    parser.add_argument("--unload-between-models", action="store_true",
                        help="unload other tested oMLX models before each model's run")
    parser.add_argument("--scribe", action="store_true", help="also send the recordings to ElevenLabs")
    parser.add_argument("--reference", type=Path, action="append", help="one hand-labeled JSON file per WAV in matching order; each segment needs start, end, and speaker")
    parser.add_argument("--out", type=Path, default=Path.cwd(), help="parent directory for a new private results folder")
    parser.add_argument("--timeout", type=int, default=900, help="seconds to wait per request")
    args = parser.parse_args()
    if not shutil.which("curl"):
        parser.error("Install curl before running the comparison")
    if args.reference and len(args.reference) != len(args.wav):
        parser.error("Supply one --reference per recording in the same order")
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    models = list(dict.fromkeys(args.model or VIBEVOICE_MODELS))

    try:
        endpoint = omlx_endpoint(args.omlx)
        durations = [wav_duration(path) for path in args.wav]
        if any(duration <= 0 for duration in durations):
            raise ValueError("Each WAV must contain audio")
        references = [
            normalize(json.loads(path.read_text()), duration)
            for path, duration in zip(args.reference or [], durations)
        ]
    except (OSError, ValueError, TypeError, wave.Error, EOFError, AttributeError) as error:
        parser.error(str(error))

    key = os.getenv("OMLX_API_KEY")
    if key is None and sys.stdin.isatty():
        key = getpass("oMLX API key (Enter for a keyless server): ").strip()
    scribe_key = os.getenv("ELEVENLABS_API_KEY", "")
    if args.scribe and not scribe_key and sys.stdin.isatty():
        scribe_key = getpass("ElevenLabs API key: ").strip()
    if args.scribe and not scribe_key:
        parser.error("--scribe requires an ElevenLabs API key")

    for name, value in (("oMLX", key), ("ElevenLabs", scribe_key if args.scribe else None)):
        if value and not all(32 < ord(character) < 127 for character in value):
            parser.error(f"{name} API key contains an invalid character")

    providers = [
        (model, endpoint, {"Authorization": f"Bearer {key}"} if key else {},
         {"model": model, "response_format": "diarized_json", "chunking_strategy": "auto"})
        for model in models
    ]
    if args.scribe:
        providers.append((
            "ElevenLabs Scribe v3", SCRIBE_URL, {"xi-api-key": scribe_key},
            {"model_id": "scribe_v3", "diarize": "true", "timestamps_granularity": "word", "tag_audio_events": "false"},
        ))

    args.out.mkdir(parents=True, exist_ok=True)
    output = Path(tempfile.mkdtemp(prefix="diarization-", dir=args.out)).resolve()
    mode = "Hand labels" if references else "Scribe v3 (proxy)" if args.scribe else f"{models[0]} (proxy)"
    report = [
        "# Meeting diarization comparison", "", f"Reference: **{mode}**.",
        "", "Lower disagreement is better. With a proxy, the score measures agreement with that model.",
        "Speaker IDs are matched by maximum overlap. Missed, extra and wrong-speaker time are",
        "percentages of reference speaker time, with overlapping speech counted per speaker.",
        "Scribe word timings are merged into turns across same-speaker gaps of up to 0.5 seconds.",
        "Scores include timing differences at boundaries. Runtimes include upload and any model load.",
    ]
    totals = defaultdict(list)
    errors = False
    all_runs = [[] for _ in args.wav]
    for number, (model, url, headers, fields) in enumerate(providers, 1):
        print(f"\n{model}", flush=True)
        blocked = None
        if args.unload_between_models and number <= len(models) and len(models) > 1:
            try:
                make_room(endpoint, headers, model, models)
            except (OSError, ValueError, TypeError, KeyError) as error:
                blocked = f"Could not unload another benchmark model: {error}"
                print(f"  {blocked}", file=sys.stderr)
                if sys.stdin.isatty():
                    answer = input(f"  In oMLX, unload the other benchmark models. Press Enter to run {model}, or type skip: ")
                    if not answer.strip():
                        blocked = None
        for index, (path, duration) in enumerate(zip(args.wav, durations), 1):
            print(f"  Recording {index}: {path.name} ({duration:.1f} s) …", flush=True)
            try:
                if blocked:
                    raise OSError(blocked)
                payload, runtime = request_transcription(url, headers, fields, path, args.timeout)
                turns = normalize(payload, duration)
                artifact = f"recording-{index}-model-{number}"
                (output / f"{artifact}.txt").write_text(transcript_text(turns), encoding="utf-8")
                data = dict(model=model, duration=duration, runtime=runtime, segments=[asdict(turn) for turn in turns])
                (output / f"{artifact}.json").write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
                note = ""
                reported = payload.get("duration") if isinstance(payload, dict) else None
                if isinstance(reported, (int, float)) and abs(reported - duration) > 1:
                    note = f"Provider duration {reported:.1f} s differs from WAV duration {duration:.1f} s."
                all_runs[index - 1].append((model, turns, runtime, artifact, note))
            except (OSError, ValueError, TypeError, AttributeError, KeyError) as error:
                errors = True
                note = str(error)
                print(f"    {note}", file=sys.stderr)
                all_runs[index - 1].append((model, None, None, None, note))


    for index, (path, duration, runs) in enumerate(zip(args.wav, durations, all_runs), 1):
        reference_name = providers[-1][0] if args.scribe else models[0]
        reference = references[index - 1] if references else next(
            (turns for model, turns, _, _, _ in runs if model == reference_name), None
        )
        report.extend([
            "", f"## Recording {index}: {path.name} ({duration:.1f} s)", "",
            "| Model | Speakers | Turns | Runtime | Disagreement | Missed | Extra | Wrong speaker | Transcript |",
            "|---|---:|---:|---:|---:|---:|---:|---:|---|",
        ])
        notes = []
        for model, turns, runtime, artifact, note in runs:
            if note:
                notes.append(f"- **{model}** — {note}")
            if turns is None:
                report.append(f"| {model} | — | — | — | — | — | — | — | Failed |")
                continue
            scores = " | ".join(["—"] * 4)
            if reference is not None and (references or model != reference_name):
                base, missed, extra, confused, windows = disagreement(reference, turns)
                if windows:
                    timestamps = ", ".join(f"{clock(start)}–{clock(end)}" for start, end in windows)
                    notes.append(f"- **{model}** — longest ranges to listen to: {timestamps}.")
                total = missed + extra + confused
                totals[model].append((base, total, runtime))
                scores = " | ".join(f"{part / base:.1%}" for part in (total, missed, extra, confused))
            report.append(
                f"| {model} | {len({t.speaker for t in turns})} | {len(turns)} | {runtime:.1f} s "
                f"| {scores} | [{artifact}.txt]({artifact}.txt) |"
            )
        if notes:
            report.extend(["", *notes])
        if reference is None:
            report.extend(["", "Reference run failed. This recording could not be scored."])

    report.extend(["", "## Across both recordings" if len(args.wav) == 2 else "## Across all recordings", ""])
    ranked = []
    for model, measurements in totals.items():
        if len(measurements) == len(args.wav):
            base, total, runtime = map(sum, zip(*measurements))
            ranked.append((total / base, runtime, model))
    if ranked:
        for score, runtime, model in sorted(ranked):
            report.append(f"- **{model}** — {score:.1%} {'error' if references else 'disagreement with the reference'}, {runtime:.1f} s total.")
    else:
        report.append("No model had scores for every recording.")
    report.append(
        "\nWhen scores are close, listen at speaker handoffs and choose based on consistent speaker IDs and runtime. "
        "For an accuracy claim, use hand-labeled timings."
    )
    result = output / "report.md"
    result.write_text("\n".join(report) + "\n", encoding="utf-8")
    print(f"\nReport: {result}")
    return int(errors)


if __name__ == "__main__":
    sys.exit(main())
