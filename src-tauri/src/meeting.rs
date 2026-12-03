use crate::audio::capture::resample_linear;
use crate::asr::compatible;
use crate::compatible_llm::Connection;
use crate::db;
use crate::state::{AppState, AudioCommand, CAPTURE_CONTROL};
use std::io::Write;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

use crate::meeting_audio::SAMPLE_RATE as WHISPER_SAMPLE_RATE;
use std::sync::{atomic::AtomicBool, Mutex};

static PROCESSING: AtomicBool = AtomicBool::new(false);

struct Processing;

impl Drop for Processing {
    fn drop(&mut self) {
        PROCESSING.store(false, Ordering::SeqCst);
    }
}

fn buffer_path(app: &tauri::AppHandle) -> std::path::PathBuf {
    app.path()
        .app_data_dir()
        .expect("no app data dir")
        .join("meeting_buffer.f32")
}

static DRAINS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DRAINED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Every ~30s of meeting, report what the drain loop is actually doing.
///
/// "RAM grew during a meeting" has two candidate causes that look identical
/// from outside the process: the capture buffer not draining (raw interleaved
/// f32 at the device rate — 1.4 GB/hr at 48kHz stereo), or something else
/// entirely. `left` distinguishes them: it is the capture backlog *after* the
/// drain, so it should sit near zero for the whole meeting. If it climbs, the
/// loop is behind or dead; if it stays flat while Activity Monitor climbs, the
/// growth is not buffered audio and the drain loop is exonerated.
fn log_drain(took: usize, left: usize, cap: usize, channels: usize, src_rate: u32) {
    use std::sync::atomic::Ordering::Relaxed;
    let total = DRAINED.fetch_add(took as u64, Relaxed) + took as u64;
    let n = DRAINS.fetch_add(1, Relaxed) + 1;
    if n % 15 != 0 {
        return;
    }
    let held = |samples: usize| samples as f64 * 4.0 / 1_048_576.0;
    eprintln!(
        "[meeting] drain #{n} ({}ch @ {}Hz): took {:.1} MB, backlog {:.1} MB (cap {:.1} MB), {:.1} MB captured total",
        channels,
        src_rate,
        held(took),
        held(left),
        held(cap),
        held(total as usize),
    );
}

/// Move whatever raw audio has accumulated to the on-disk 16 kHz mono buffer
/// (f32-le, ~220 MB/hr on disk, flat RAM — see the `drain_rss` test). The whole move happens under the
/// file lock so concurrent drains can't interleave chunks out of order.
/// ponytail: per-chunk linear resampling leaves a one-sample seam every
/// drain; inaudible to ASR at 16 kHz.
fn drain_captured(app: &tauri::AppHandle, session_id: u64) {
    let state = app.state::<AppState>();
    let channels = (state.device_config.lock().unwrap().channels() as usize).max(1);
    let src_rate = state.device_config.lock().unwrap().sample_rate().0;

    let mut file_lock = state.meeting_file.lock().unwrap();
    if state.meeting_session_id.load(Ordering::SeqCst) != session_id {
        return;
    }
    let Some(file) = file_lock.as_mut() else {
        return;
    };
    let captured = state.meeting_captured.lock().unwrap().clone();
    let Some(captured) = captured else { return };
    let (chunk, left, cap): (Vec<f32>, usize, usize) = {
        let mut raw = captured.lock().unwrap();
        let take = raw.len() - raw.len() % channels;
        if take == 0 {
            return;
        }
        let chunk = raw.drain(..take).collect();
        (chunk, raw.len(), raw.capacity())
    };
    log_drain(chunk.len(), left, cap, channels, src_rate);
    let mono: Vec<f32> = if channels > 1 {
        chunk
            .chunks(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect()
    } else {
        chunk
    };
    let bytes: Vec<u8> = resample_linear(&mono, src_rate, WHISPER_SAMPLE_RATE)
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect();
    if let Err(e) = file.write_all(&bytes) {
        eprintln!("meeting buffer write failed: {}", e);
    }
}

/// Read the on-disk buffer back as f32 samples, one block at a time.
///
/// `fs::read` + `chunks_exact(4).collect()` keeps the whole `Vec<u8>` borrowed
/// for the duration of the collect, so both it and the `Vec<f32>` are live at
/// once — 2x the file, ~440 MB for an hour-long meeting, before diarization or
/// ASR allocates anything. This holds the output plus one 64 KB block.
fn read_buffer_f32(path: &std::path::Path) -> std::io::Result<Vec<f32>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    // Trailing bytes of a torn final write can't form a sample; drop them.
    let mut left = file.metadata()?.len() as usize / 4 * 4;
    let mut out: Vec<f32> = Vec::with_capacity(left / 4);
    // A multiple of 4, so a sample never straddles two blocks.
    let mut block = [0u8; 65536];
    while left > 0 {
        let n = left.min(block.len());
        file.read_exact(&mut block[..n])?;
        out.extend(
            block[..n]
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap())),
        );
        left -= n;
    }
    Ok(out)
}

/// Meeting audio skips the dictation preprocessing in `recording.rs` — it comes
/// straight off the drain loop. Two things still have to happen: some cpal
/// drivers hand back unnormalized integers as f32, and room audio across a
/// table sits an order of magnitude below dictation into a close mic, deep in
/// the log-mel floor. Both wreck ASR *and* the speaker embeddings diarization
/// clusters on.
fn normalize_for_asr(audio: Vec<f32>) -> Vec<f32> {
    let mut audio = audio;
    for sample in &mut audio {
        if !sample.is_finite() {
            *sample = 0.0;
        }
    }
    let peak = audio.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    if peak > 1.0 {
        println!("[meeting] normalizing, peak was {}", peak);
        for s in audio.iter_mut() {
            *s /= peak;
        }
        return audio;
    }
    // 20ms frames, same as dictation.
    let rms = crate::recording::speech_rms(&audio, WHISPER_SAMPLE_RATE as usize / 50);
    let gain = crate::recording::boost_gain(rms, peak);
    if gain > 1.0 {
        println!("[meeting] boosting {:.1}x (rms {:.5})", gain, rms);
        for s in audio.iter_mut() {
            *s *= gain;
        }
    }
    audio
}

/// Measure only samples delivered since the last meter tick. Silence is a
/// valid level, while a stalled stream produces no reading at all.
fn meeting_input_db(samples: &[f32], cursor: &mut usize) -> Option<f32> {
    let start = (*cursor).max(samples.len().saturating_sub(8192));
    if start >= samples.len() {
        return None;
    }
    *cursor = samples.len();
    let samples = &samples[start..];
    let power = samples.iter().filter(|sample| sample.is_finite())
        .map(|sample| sample.clamp(-1.0, 1.0).powi(2))
        .sum::<f32>() / samples.len() as f32;
    Some(10.0 * power.max(1e-6).log10())
}

pub fn start_meeting(app: &tauri::AppHandle) -> Result<(), String> {
    crate::recording::reposition_hud_to_cursor(app);
    let guard = CAPTURE_CONTROL.lock().unwrap();
    if PROCESSING.load(Ordering::SeqCst) {
        return Err("Wait for the current meeting job to finish".into());
    }
    let state = app.state::<AppState>();

    if state.is_recording.load(Ordering::SeqCst) {
        return Err("Dictation in progress — stop it first".to_string());
    }
    if state.is_meeting_recording.load(Ordering::SeqCst) {
        return Err("Meeting recording already in progress".to_string());
    }

    let settings = state.settings.lock().unwrap().clone();
    *state.meeting_asr.lock().unwrap() = compatible::selected(
        &db::Db::new(app),
        settings.meeting_engine_id.as_deref() == Some(compatible::ID),
    );
    let session_id = state.meeting_session_id.fetch_add(1, Ordering::SeqCst) + 1;
    let captured = std::sync::Arc::new(Mutex::new(Vec::new()));
    let path = buffer_path(app);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = std::fs::File::create(&path)
        .map_err(|e| format!("Cannot create meeting buffer file: {}", e))?;
    *state.meeting_file.lock().unwrap() = Some(file);

    if state
        .audio_tx
        .send(AudioCommand::Start(captured.clone(), settings.microphone))
        .is_err()
    {
        *state.meeting_file.lock().unwrap() = None;
        let _ = std::fs::remove_file(&path);
        return Err("Audio thread unavailable".to_string());
    }
    *state.meeting_captured.lock().unwrap() = Some(captured.clone());
    state.is_meeting_recording.store(true, Ordering::SeqCst);
    let start_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    state.meeting_start_ms.store(start_ms, Ordering::SeqCst);

    DRAINS.store(0, Ordering::SeqCst);
    DRAINED.store(0, Ordering::SeqCst);

    let _ = app.emit("patter://meeting_state", "recording");

    // Measure input at 10 Hz and keep the existing two-second disk drain.
    let app_handle = app.clone();
    thread::spawn(move || {
        let state = app_handle.state::<AppState>();
        let active = || state.is_meeting_recording.load(Ordering::SeqCst)
            && state.meeting_session_id.load(Ordering::SeqCst) == session_id;
        let mut last_drain = Instant::now();
        let mut cursor = 0;
        while active() {
            thread::sleep(Duration::from_millis(100));
            if !active() { break; }
            let level = meeting_input_db(&captured.lock().unwrap(), &mut cursor);
            if let Some(level) = level {
                let _ = app_handle.emit("patter://meeting_input_db", level);
            }
            if last_drain.elapsed() >= Duration::from_secs(2) {
                drain_captured(&app_handle, session_id);
                cursor = 0;
                last_drain = Instant::now();
            }
        }
        eprintln!(
            "[meeting] drain loop exited cleanly after {} drains",
            DRAINS.load(Ordering::SeqCst)
        );
    });

    drop(guard);
    crate::tray::refresh(app);
    Ok(())
}

/// Cancels a meeting in progress: while still capturing, discards the buffer
/// immediately (no transcription); once stopped, flags the running pipeline
/// to bail at its next checkpoint. Stopped recordings are kept.
pub fn cancel_meeting(app: &tauri::AppHandle) -> Result<(), String> {
    let guard = CAPTURE_CONTROL.lock().unwrap();
    let state = app.state::<AppState>();

    if state.is_meeting_recording.load(Ordering::SeqCst) {
        state.is_meeting_recording.store(false, Ordering::SeqCst);
        let _ = state.audio_tx.send(AudioCommand::Stop);
        *state.meeting_file.lock().unwrap() = None;
        state.meeting_captured.lock().unwrap().take();
        *state.meeting_asr.lock().unwrap() = Ok(None);
        let _ = std::fs::remove_file(buffer_path(app));
        let _ = app.emit("patter://meeting_state", "idle");
        drop(guard);
        crate::tray::refresh(app);
        return Ok(());
    }

    state.meeting_session_id.fetch_add(1, Ordering::SeqCst);
    let _ = app.emit("patter://meeting_state", "idle");
    Ok(())
}

/// Checks whether the current job is still allowed to publish its results.
fn bail_if_cancelled(app: &tauri::AppHandle, session_id: u64) -> bool {
    let state = app.state::<AppState>();
    state.meeting_session_id.load(Ordering::SeqCst) != session_id
}

pub fn stop_meeting(app: &tauri::AppHandle, num_speakers: Option<i32>) -> Result<(), String> {
    let guard = CAPTURE_CONTROL.lock().unwrap();
    let state = app.state::<AppState>();
    if !state.is_meeting_recording.load(Ordering::SeqCst) {
        return Err("No meeting recording in progress".into());
    }
    if num_speakers.is_some_and(|count| !(1..=20).contains(&count)) {
        return Err("Enter a speaker count between 1 and 20".into());
    }

    let session_id = state.meeting_session_id.load(Ordering::SeqCst);
    let (stopped, wait) = std::sync::mpsc::channel();
    if state.audio_tx.send(AudioCommand::StopMeeting(stopped)).is_ok() {
        let _ = wait.recv_timeout(Duration::from_millis(500));
    }
    drain_captured(app, session_id);
    *state.meeting_file.lock().unwrap() = None;
    state.meeting_captured.lock().unwrap().take();
    state.is_meeting_recording.store(false, Ordering::SeqCst);

    let speech = std::mem::replace(&mut *state.meeting_asr.lock().unwrap(), Ok(None));
    let timestamp_ms = state.meeting_start_ms.load(Ordering::SeqCst);
    let id = format!("recording-{}", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    let path = buffer_path(app);
    let raw_path = path.with_file_name(format!("{id}.f32"));
    if let Err(error) = std::fs::rename(&path, &raw_path) {
        let message = format!("Could not finalize the meeting buffer: {error}");
        let _ = app.emit("patter://meeting_state", "idle");
        drop(guard);
        crate::tray::refresh(app);
        return Err(message);
    }

    let db = db::Db::new(app);
    let settings = state.settings.lock().unwrap().clone();
    let app_handle = app.clone();
    PROCESSING.store(true, Ordering::SeqCst);
    let _ = app.emit("patter://meeting_state", "transcribing");
    drop(guard);
    crate::tray::refresh(app);
    thread::spawn(move || {
        let _processing = Processing;
        let cancelled = || bail_if_cancelled(&app_handle, session_id);
        let notify_error = |message: &str| {
            if !cancelled() {
                let _ = app_handle.emit("patter://meeting_state", format!("error: {message}"));
            }
        };
        let raw = match read_buffer_f32(&raw_path) {
            Ok(raw) if !raw.is_empty() => raw,
            Ok(_) => {
                let _ = std::fs::remove_file(&raw_path);
                notify_error("No audio captured");
                return;
            }
            Err(error) => {
                notify_error(&format!("Could not read the capture. The buffer was retained as {id}.f32 ({error})"));
                return;
            }
        };

        let audio = normalize_for_asr(raw);
        let duration_seconds = audio.len() as f32 / WHISPER_SAMPLE_RATE as f32;
        let audio_path = db.meeting_recording_path(&id).unwrap();
        if let Err(error) = crate::meeting_audio::save(&audio_path, &audio) {
            notify_error(&format!("Could not save WAV. The buffer was retained as {id}.f32 ({error})"));
            return;
        }
        let title = format!("Meeting · {} min", (duration_seconds / 60.0).ceil() as u32);
        let record = db::MeetingRecord {
            id: id.clone(), timestamp_ms, title, duration_seconds, has_recording: true,
            transcript: String::new(), summary: String::new(), minutes: Vec::new(),
            decisions: Vec::new(), action_items: Vec::new(),
        };
        if let Err(error) = db.add_meeting(record.clone()) {
            notify_error(&format!("Could not save meeting details. The WAV was retained as {id}.wav ({error})"));
            return;
        }
        let _ = std::fs::remove_file(&raw_path);
        let _ = app_handle.emit("patter://meetings_updated", ());
        if cancelled() { return; }
        process_recording(&app_handle, &settings, speech, audio, &record, num_speakers, session_id);
    });

    Ok(())
}

pub(crate) fn retry_transcription(app: &tauri::AppHandle, id: String) -> Result<(), String> {
    let _guard = CAPTURE_CONTROL.lock().unwrap();
    let state = app.state::<AppState>();
    if PROCESSING.load(Ordering::SeqCst) || state.is_meeting_recording.load(Ordering::SeqCst) {
        return Err("Wait for the current meeting job to finish".into());
    }
    let db = db::Db::new(app);
    let record = db.get_meetings().into_iter().find(|record| record.id == id && record.has_recording)
        .ok_or("Recording unavailable")?;
    let path = db.meeting_recording_path(&id).ok_or("Recording unavailable")?;
    let settings = state.settings.lock().unwrap().clone();
    let speech = compatible::selected(&db, settings.meeting_engine_id.as_deref() == Some(compatible::ID))?;
    let session_id = state.meeting_session_id.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    PROCESSING.store(true, Ordering::SeqCst);
    let _ = app.emit("patter://meeting_state", "transcribing");
    thread::spawn(move || {
        let _processing = Processing;
        match crate::meeting_audio::load(&path) {
            Ok(audio) => process_recording(&app, &settings, Ok(speech), audio, &record, None, session_id),
            Err(error) if !bail_if_cancelled(&app, session_id) => {
                eprintln!("Could not read recording for transcription: {error}");
                let _ = app.emit("patter://meeting_state", "error: Could not read the saved recording");
            }
            Err(_) => {}
        }
    });
    Ok(())
}

fn process_recording(
    app: &tauri::AppHandle,
    settings: &db::Settings,
    speech: Result<Option<Connection>, String>,
    audio: Vec<f32>,
    record: &db::MeetingRecord,
    num_speakers: Option<i32>,
    session_id: u64,
) {
    let cancelled = || bail_if_cancelled(app, session_id);
    let fail = |message: &str| {
        if !cancelled() {
            let _ = app.emit("patter://meeting_state", format!("error: {message}. Recording saved"));
        }
    };
    if cancelled() { return; }
    if audio.len() < WHISPER_SAMPLE_RATE as usize {
        fail("Audio is too short to transcribe");
        return;
    }
    let speech = match speech {
        Ok(speech) => speech,
        Err(error) => { fail(&error); return; }
    };
    let state = app.state::<AppState>();
    let mut engine = state.engine.clone();
    if speech.is_none() {
        if let Some(id) = settings.meeting_engine_id.as_deref().filter(|id| *id != compatible::ID) {
            let active_id = state.active_engine_id.lock().unwrap().clone();
            if active_id.as_deref() != Some(id) {
                let _ = app.emit("patter://meeting_progress", format!("Loading {id}…"));
                match crate::commands::build_engine(&state.model_manager, id) {
                    Ok(loaded) => engine = std::sync::Arc::new(Mutex::new(Some(loaded))),
                    Err(error) => {
                        eprintln!("Could not load meeting model {id}: {error}");
                        fail("Could not load the selected meeting speech model");
                        return;
                    }
                }
            }
        }
    }

    let transcribe = |samples: &[f32]| {
        if let Some(connection) = &speech {
            compatible::transcribe(connection, samples, &settings.language, cancelled)
        } else {
            let mut engine_lock = engine.lock().unwrap();
            let engine = engine_lock.as_mut().ok_or_else(|| anyhow::anyhow!("No speech model loaded"))?;
            engine.set_whisper_mode(false);
            let prompt = (!settings.custom_prompt.trim().is_empty()).then_some(settings.custom_prompt.as_str());
            engine.transcribe(samples, prompt, Some(&settings.language))
        }
    };

    // Keep the original timeline so playback positions match the detected turns.
    let mut transcript = String::new();
    let provider_speakers = speech.as_ref().filter(|_| settings.meeting_provider_speakers);
    if let Some(connection) = provider_speakers {
        let _ = app.emit("patter://meeting_progress", "Transcribing with provider speaker labels…");
        let speakers = if settings.meeting_diarized_json {
            compatible::SpeakerResponse::DiarizedJson
        } else {
            compatible::SpeakerResponse::ProviderDefault
        };
        match compatible::transcribe_audio(connection, &audio, &settings.language, speakers, cancelled) {
            Ok((text, labelled)) => {
                transcript = text;
                if !labelled && !transcript.is_empty() && !cancelled() {
                    let _ = app.emit("patter://meeting_warning", "The provider returned a transcript without speaker labels.");
                }
            }
            Err(error) => { fail(&error.to_string()); return; }
        }
    } else if settings.diarize_meetings {
        if crate::diarize::models_downloaded(app) {
            match crate::diarize::speaker_turns(app, &audio, num_speakers) {
                Ok(turns) => {
                    match crate::diarize::transcribe_turns(app, &audio, &turns, &transcribe, cancelled) {
                        Ok(text) => transcript = text,
                        Err(error) if speech.is_some() => { fail(&error.to_string()); return; }
                        Err(error) => eprintln!("Speaker turn transcription failed: {error}"),
                    }
                }
                Err(error) => eprintln!("Speaker detection failed: {error}"),
            }
        }
        if !cancelled() && transcript.is_empty() {
            let _ = app.emit("patter://meeting_warning", "Speaker labels unavailable. Transcribing without labels.");
        }
    }
    if cancelled() { return; }
    if transcript.is_empty() && provider_speakers.is_none() {
        let _ = app.emit("patter://meeting_progress", if speech.is_some() { "Transcribing with custom provider…" } else { "" });
        match transcribe(&audio) {
            Ok(text) => transcript = text,
            Err(error) => { fail(&error.to_string()); return; }
        }
    }
    if cancelled() { return; }
    let transcript = crate::dictionary::apply(&transcript, &settings.custom_prompt, &settings.dictionary_aliases);
    if transcript.trim().is_empty() {
        fail("No speech transcribed");
        return;
    }
    let db = db::Db::new(app);
    {
        let _guard = CAPTURE_CONTROL.lock().unwrap();
        if cancelled() { return; }
        match db.replace_meeting_transcript(&record.id, &record.transcript, &transcript) {
            Ok(true) => {}
            Ok(false) => { fail("The meeting changed while transcribing"); return; }
            Err(_) => { fail("Could not save the transcript"); return; }
        }
    }
    let _ = app.emit("patter://meetings_updated", ());
    drop(audio);
    if !record.transcript.trim().is_empty() {
        let _ = app.emit("patter://meeting_state", "idle");
        return;
    }
    let default_title = format!("Meeting · {} min", (record.duration_seconds / 60.0).ceil() as u32);
    summarize(app, &db, settings, &record.id, &transcript, record.title == default_title, session_id);
}

pub(crate) fn regenerate_summary(app: &tauri::AppHandle, id: String) -> Result<(), String> {
    let _guard = CAPTURE_CONTROL.lock().unwrap();
    let state = app.state::<AppState>();
    if PROCESSING.load(Ordering::SeqCst) || state.is_meeting_recording.load(Ordering::SeqCst) {
        return Err("Wait for the current meeting job to finish".into());
    }
    let db = db::Db::new(app);
    let meeting = db.get_meetings().into_iter().find(|m| m.id == id).ok_or("Meeting not found")?;
    if meeting.transcript.trim().is_empty() {
        return Err("Add a transcript before generating notes".into());
    }
    let settings = state.settings.lock().unwrap().clone();
    if !summary_enabled(&settings) {
        return Err("Select a meeting notes provider in Intelligence".into());
    }
    let session_id = state.meeting_session_id.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    PROCESSING.store(true, Ordering::SeqCst);
    thread::spawn(move || {
        let _processing = Processing;
        summarize(&app, &db, &settings, &id, &meeting.transcript, false, session_id);
    });
    Ok(())
}

fn summary_enabled(settings: &db::Settings) -> bool {
    settings.meeting_compatible_llm || settings.meeting_ollama_model.is_some() || settings.ollama_model.is_some()
}

fn summarize(app: &tauri::AppHandle, db: &db::Db, settings: &db::Settings, id: &str, transcript: &str, set_title: bool, session_id: u64) {
    let cancelled = || bail_if_cancelled(app, session_id);
    if cancelled() { return; }
    if summary_enabled(settings) {
        let _ = app.emit("patter://meeting_state", "summarizing");
    }
    let result = crate::compatible_llm::summarize(db, settings, transcript, |current, total| {
        if !cancelled() && total > 1 {
            let message = if current < total {
                format!("Summarizing part {}/{}", current, total - 1)
            } else {
                "Synthesizing final summary".into()
            };
            let _ = app.emit("patter://meeting_progress", message);
        }
    }, cancelled);
    if cancelled() { return; }
    let status = match result {
        Ok(Some(analysis)) => {
            if matches!(db.update_meeting_analysis(id, analysis, set_title), Ok(true)) {
                let _ = app.emit("patter://meetings_updated", ());
                "idle".into()
            } else {
                "error: Could not save notes".into()
            }
        }
        Ok(None) => "idle".into(),
        Err(error) => format!("error: Could not generate notes ({error}). Transcript saved. Use Regenerate Notes to try again."),
    };
    let _ = app.emit("patter://meeting_state", status);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One second of a 200 Hz tone at `amp`, at the meeting sample rate.
    fn tone(amp: f32) -> Vec<f32> {
        (0..WHISPER_SAMPLE_RATE as usize)
            .map(|i| {
                amp * (i as f32 * 2.0 * std::f32::consts::PI * 200.0
                    / WHISPER_SAMPLE_RATE as f32)
                    .sin()
            })
            .collect()
    }

    fn peak_of(a: &[f32]) -> f32 {
        a.iter().map(|s| s.abs()).fold(0.0f32, f32::max)
    }

    #[test]
    fn meeting_meter_distinguishes_silence_signal_and_stalled_input() {
        let mut cursor = 0;
        let mut captured = vec![0.0, 0.0];
        assert!((meeting_input_db(&captured, &mut cursor).unwrap() + 60.0).abs() < 0.01);
        assert_eq!(meeting_input_db(&captured, &mut cursor), None);
        captured.extend([0.1, -0.1]);
        let db = meeting_input_db(&captured, &mut cursor).unwrap();
        assert!((db + 20.0).abs() < 0.01);
        captured.clear();
        cursor = 0;
        assert_eq!(meeting_input_db(&captured, &mut cursor), None);
    }

    #[test]
    fn read_buffer_f32_round_trips_across_block_boundaries() {
        // Spans several 64KB blocks and ends mid-block, so the loop's last
        // partial read is exercised.
        let samples: Vec<f32> = (0..40_000).map(|i| (i as f32 * 0.01).sin()).collect();
        let path = std::env::temp_dir().join("patter_read_roundtrip.f32");
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(read_buffer_f32(&path).unwrap(), samples);

        // A torn final write leaves bytes that can't form a sample: drop them
        // rather than failing the whole read and losing the meeting.
        std::fs::write(&path, &bytes[..bytes.len() - 3]).unwrap();
        let torn = read_buffer_f32(&path).unwrap();
        assert_eq!(torn.len(), samples.len() - 1);
        assert_eq!(torn[..], samples[..samples.len() - 1]);

        std::fs::write(&path, [0u8; 2]).unwrap();
        assert!(read_buffer_f32(&path).unwrap().is_empty());
        let _ = std::fs::remove_file(&path);
    }

    /// Measurement: peak RSS reading an hour-long buffer back, block-wise
    /// versus the `fs::read` + `chunks_exact` it replaced.
    /// `cargo test read_rss -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn read_rss() {
        let rss = || -> i64 {
            let out = std::process::Command::new("ps")
                .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
        };
        // One hour at 16kHz mono f32.
        let path = std::env::temp_dir().join("patter_read_rss.f32");
        {
            let mut f = std::fs::File::create(&path).unwrap();
            let block: Vec<u8> = (0..16_384u32).flat_map(|i| (i as f32).to_le_bytes()).collect();
            for _ in 0..(WHISPER_SAMPLE_RATE as usize * 3600 / 16_384) {
                f.write_all(&block).unwrap();
            }
        }
        let mb = std::fs::metadata(&path).unwrap().len() as f64 / 1_048_576.0;
        let base = rss();
        println!("file {:.0} MB | baseline rss {} KB", mb, base);

        let a = read_buffer_f32(&path).unwrap();
        println!("block-wise: rss +{} KB ({} samples)", rss() - base, a.len());
        drop(a);

        let bytes = std::fs::read(&path).unwrap();
        let b: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
            .collect();
        println!("fs::read:   rss +{} KB ({} samples)", rss() - base, b.len());
        drop((bytes, b));
        let _ = std::fs::remove_file(&path);
    }

    /// Measurement, not an assertion: replays the drain loop's exact allocation
    /// pattern for a simulated meeting and reports RSS, to settle whether
    /// in-flight meeting audio accumulates in memory.
    /// `cargo test drain_rss -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn drain_rss() {
        const SRC_RATE: u32 = 48_000;
        const CHANNELS: usize = 2;
        let rss = || -> i64 {
            let out = std::process::Command::new("ps")
                .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
        };

        let path = std::env::temp_dir().join("patter_drain_rss.f32");
        let mut file = std::fs::File::create(&path).unwrap();
        let mut raw: Vec<f32> = Vec::new();
        let base = rss();
        println!("baseline rss {} KB", base);

        // 30 minutes of meeting, one drain every 2s.
        for i in 0..900 {
            // 2s of interleaved stereo, as the cpal callback appends it.
            raw.extend((0..SRC_RATE as usize * 2 * CHANNELS).map(|n| (n as f32 * 0.001).sin()));
            let take = raw.len() - raw.len() % CHANNELS;
            let chunk: Vec<f32> = raw.drain(..take).collect();
            let mono: Vec<f32> = chunk
                .chunks(CHANNELS)
                .map(|f| f.iter().sum::<f32>() / CHANNELS as f32)
                .collect();
            let bytes: Vec<u8> = resample_linear(&mono, SRC_RATE, WHISPER_SAMPLE_RATE)
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect();
            file.write_all(&bytes).unwrap();
            if i % 300 == 299 {
                println!(
                    "{:>2} min: rss {} KB (+{} KB) | raw buffer len {} cap {}",
                    (i + 1) * 2 / 60,
                    rss(),
                    rss() - base,
                    raw.len(),
                    raw.capacity()
                );
            }
        }
        drop(file);
        let mb = std::fs::metadata(&path).unwrap().len() as f64 / 1_048_576.0;
        println!("buffer file {:.0} MB for 30 min => {:.0} MB/hr", mb, mb * 2.0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn normalize_scales_down_unnormalized_driver_output() {
        // cpal handing back raw integers as f32.
        let out = normalize_for_asr(tone(8000.0));
        assert!((peak_of(&out) - 1.0).abs() < 1e-3, "peak {}", peak_of(&out));
    }

    #[test]
    fn normalize_lifts_quiet_room_audio() {
        // Far-field speech across a conference table: boost targets RMS 0.1,
        // which for a sine is a 0.141 peak — well clear of clipping.
        let out = normalize_for_asr(tone(0.02));
        let rms = (out.iter().map(|s| s * s).sum::<f32>() / out.len() as f32).sqrt();
        assert!((rms - 0.1).abs() < 0.01, "rms {rms}");
        assert!(peak_of(&out) <= 0.95, "peak {}", peak_of(&out));
    }

    #[test]
    fn normalize_leaves_healthy_audio_and_nans_alone() {
        // Already at a good level — no attenuation.
        let out = normalize_for_asr(tone(0.4));
        assert!((peak_of(&out) - 0.4).abs() < 1e-3, "peak {}", peak_of(&out));

        // A NaN from a flaky driver must not poison the whole buffer.
        let mut audio = tone(0.4);
        audio[100] = f32::NAN;
        assert!(normalize_for_asr(audio).iter().all(|s| s.is_finite()));
    }
}
