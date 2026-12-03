use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractorConfig,
};
use tauri::{Emitter, Manager};

use crate::state::AppState;

pub const SEGMENTATION_ID: &str = "diar-segmentation";
pub const EMBEDDING_ID: &str = "diar-embedding";

/// Merge adjacent segments of the same speaker when the gap between them is
/// shorter than this — fewer, longer transcription calls and cleaner output.
const MERGE_GAP_SECONDS: f32 = 1.0;

pub fn models_downloaded(app: &tauri::AppHandle) -> bool {
    let mm = &app.state::<AppState>().model_manager;
    mm.is_downloaded(SEGMENTATION_ID) && mm.is_downloaded(EMBEDDING_ID)
}

pub(crate) fn fmt_ts(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, sec)
    } else {
        format!("{:02}:{:02}", m, sec)
    }
}

/// Detect speaker changes on-device and merge adjacent segments into turns.
pub(crate) fn speaker_turns(
    app: &tauri::AppHandle,
    audio: &[f32],
    num_speakers: Option<i32>,
) -> Result<Vec<(i32, f32, f32)>, String> {
    let (seg_path, emb_path) = {
        let mm = &app.state::<AppState>().model_manager;
        (
            mm.variant_file_path(SEGMENTATION_ID)
                .ok_or("segmentation model missing")?,
            mm.variant_file_path(EMBEDDING_ID)
                .ok_or("embedding model missing")?,
        )
    };

    {
        let state = app.state::<AppState>();
        state
            .model_manager
            .verify_variant(SEGMENTATION_ID)
            .map_err(|e| e.to_string())?;
        state
            .model_manager
            .verify_variant(EMBEDDING_ID)
            .map_err(|e| e.to_string())?;
    }
    let config = OfflineSpeakerDiarizationConfig {
        segmentation: OfflineSpeakerSegmentationModelConfig {
            pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                model: Some(seg_path.to_string_lossy().into_owned()),
            },
            ..Default::default()
        },
        embedding: SpeakerEmbeddingExtractorConfig {
            model: Some(emb_path.to_string_lossy().into_owned()),
            ..Default::default()
        },
        // Auto (-1) estimates speaker count via a distance threshold, which can
        // badly over-segment on some recordings; an explicit count from the
        // user forces exact clustering instead.
        clustering: FastClusteringConfig {
            num_clusters: num_speakers.unwrap_or(-1),
            ..Default::default()
        },
        ..Default::default()
    };

    let _ = app.emit("patter://meeting_progress", "Detecting speakers…");
    let diarizer = OfflineSpeakerDiarization::create(&config).ok_or("failed to create diarizer")?;
    let result = diarizer.process(audio).ok_or("diarization failed")?;
    let segments = result.sort_by_start_time();
    if segments.is_empty() {
        return Err("no speaker segments found".to_string());
    }

    // Collapse consecutive same-speaker segments into turns.
    let mut turns: Vec<(i32, f32, f32)> = Vec::new();
    for seg in &segments {
        if let Some(last) = turns.last_mut() {
            if last.0 == seg.speaker && seg.start - last.2 < MERGE_GAP_SECONDS {
                last.2 = last.2.max(seg.end);
                continue;
            }
        }
        turns.push((seg.speaker, seg.start, seg.end));
    }

    Ok(turns)
}

pub(crate) fn transcribe_turns(
    app: &tauri::AppHandle,
    audio: &[f32],
    turns: &[(i32, f32, f32)],
    transcribe: impl Fn(&[f32]) -> anyhow::Result<String>,
    cancelled: impl Fn() -> bool,
) -> anyhow::Result<String> {
    const SAMPLE_RATE: usize = crate::meeting_audio::SAMPLE_RATE as usize;
    // Number speakers by order of first appearance, not pyannote's indices.
    let mut speaker_order: Vec<i32> = Vec::new();
    for (spk, _, _) in turns {
        if !speaker_order.contains(spk) {
            speaker_order.push(*spk);
        }
    }

    let total = turns.len();
    let mut lines: Vec<String> = Vec::new();
    for (i, (spk, start, end)) in turns.iter().enumerate() {
        if cancelled() {
            anyhow::bail!("Transcription cancelled");
        }
        let _ = app.emit(
            "patter://meeting_progress",
            format!("Transcribing turn {} of {}", i + 1, total),
        );
        let s = ((*start * SAMPLE_RATE as f32) as usize).min(audio.len());
        let e = ((*end * SAMPLE_RATE as f32).ceil() as usize).min(audio.len());
        if e <= s {
            continue;
        }
        // Whisper needs >= 1s of audio. Pad with silence rather than extending
        // into the neighbouring audio: sub-second turns are backchannels
        // ("yeah", "right"), and the second after one of those belongs to the
        // *next* speaker, whose words then get attributed to this one.
        let mut turn = audio[s..e].to_vec();
        if turn.len() < SAMPLE_RATE {
            turn.resize(SAMPLE_RATE, 0.0);
        }

        let text = transcribe(&turn)?;
        if cancelled() {
            anyhow::bail!("Transcription cancelled");
        }
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            let n = speaker_order.iter().position(|x| x == spk).unwrap() + 1;
            let line = format!("[{}] Speaker {}: {}", fmt_ts(f64::from(*start)), n, text);
            // Stream each completed turn with its index so repeated events replace the same row.
            let _ = app.emit("patter://meeting_partial", (i, &line));
            lines.push(line);
        }
    }

    Ok(lines.join("\n"))
}
