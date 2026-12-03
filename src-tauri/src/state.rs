use crate::asr::ASREngine;
use crate::models;
use std::sync::{atomic::AtomicBool, mpsc::Sender, Arc, Mutex};

// Dictation and meetings share the input stream. Serialize their capture transitions.
pub(crate) static CAPTURE_CONTROL: Mutex<()> = Mutex::new(());

pub(crate) type CaptureBuffer = Arc<Mutex<Vec<f32>>>;

pub enum AudioCommand {
    Start(CaptureBuffer, Option<String>),
    Stop,
    StopMeeting(Sender<()>),
    Reconnect {
        stream_id: u64,
        captured: CaptureBuffer,
    },
}

pub struct AppState {
    pub captured: Mutex<Option<CaptureBuffer>>,
    pub audio_tx: Sender<AudioCommand>,
    pub device_config: Arc<Mutex<cpal::SupportedStreamConfig>>,
    pub is_recording: Arc<AtomicBool>,
    pub is_paused: Arc<AtomicBool>,
    /// App the user was in when recording started — the paste target.
    pub output_target: Arc<Mutex<Option<u64>>>,
    pub frontmost_app: Arc<Mutex<Option<String>>>,
    /// Text selected in the target app when a command-mode recording started.
    /// `Some` marks this dictation as an instruction to rewrite that text
    /// rather than as text to paste; cleared at the start of every recording so
    /// a plain dictation can never inherit a stale selection.
    pub command_selection: Arc<Mutex<Option<String>>>,
    pub meeting_captured: Mutex<Option<CaptureBuffer>>,
    /// Open handle to the on-disk meeting buffer (16 kHz mono f32-le), so long
    /// meetings hold at most a couple seconds of raw audio in RAM. The mutex
    /// also orders concurrent drains.
    pub meeting_file: Arc<Mutex<Option<std::fs::File>>>,
    pub is_meeting_recording: Arc<AtomicBool>,
    /// Wall-clock start (ms since epoch) of the current meeting recording, so
    /// any UI that mounts mid-meeting (not just the always-running HUD) can
    /// compute the same elapsed time instead of counting from 0 at mount.
    pub meeting_start_ms: Arc<std::sync::atomic::AtomicU64>,
    /// Set by `cancel_meeting` (increments ID) to tell the post-recording pipeline (transcribe
    /// → diarize → summarize) to bail at its next checkpoint instead of saving.
    pub meeting_session_id: Arc<std::sync::atomic::AtomicU64>,
    /// Set by `cancel` (for dictation) to tell the post-recording pipeline
    /// to bail at its next checkpoint instead of saving.
    pub dictation_session_id: Arc<std::sync::atomic::AtomicU64>,
    // Snapshot the selected endpoint and credentials when capture begins.
    pub dictation_asr: Mutex<Option<crate::compatible_llm::Connection>>,
    pub meeting_asr: Mutex<Result<Option<crate::compatible_llm::Connection>, String>>,
    pub engine: Arc<Mutex<Option<Box<dyn ASREngine>>>>,
    pub active_engine_id: Arc<Mutex<Option<String>>>,
    pub model_manager: models::registry::ModelManager,
    pub settings: Arc<Mutex<crate::db::Settings>>,
}
