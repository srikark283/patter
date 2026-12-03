use crate::asr;
use crate::compatible_llm::{Connection, ConnectionStatus, Endpoint};
use crate::db;
use crate::models;
use crate::recording;
use crate::state::AppState;
use std::sync::atomic::Ordering;
use tauri::{Emitter, Manager, WebviewUrl};
use window_vibrancy::{apply_vibrancy, NSVisualEffectMaterial};
use tauri_plugin_window_state::{AppHandleExt, StateFlags, WindowExt};

#[tauri::command]
pub async fn download_model(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let app_handle = app.clone();
    let progress_id = id.clone();

    state.model_manager.download_variant(&id, move |pct| {
        let _ = app_handle.emit("download_progress", models::registry::DownloadProgress {
            id: progress_id.clone(),
            pct,
        });
    }).await.map_err(|e| e.to_string())?;

    Ok(())
}

#[tauri::command]
pub fn is_model_downloaded(app: tauri::AppHandle, id: String) -> bool {
    app.state::<AppState>().model_manager.is_downloaded(&id)
}

/// Every model's state plus the bytes any incomplete one is holding, in one
/// call — the dashboard previously fired one `is_model_downloaded` per catalog
/// entry on mount, and a boolean couldn't express "on disk but broken".
#[tauri::command]
pub fn get_model_states(app: tauri::AppHandle) -> Vec<(String, models::registry::ModelState, u64)> {
    let mm = &app.state::<AppState>().model_manager;
    models::registry::all_ids()
        .into_iter()
        .map(|id| {
            let state = mm.state(id);
            let stray = if state == models::registry::ModelState::Partial {
                mm.stray_bytes(id)
            } else {
                0
            };
            (id.to_string(), state, stray)
        })
        .collect()
}

#[tauri::command]
pub fn delete_model(app: tauri::AppHandle, id: String) -> Result<(), String> {
    app.state::<AppState>().model_manager.delete_variant(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_ollama_models() -> Result<Vec<String>, String> {
    crate::ollama::list_models()
}

#[tauri::command]
pub fn start_meeting_recording(app: tauri::AppHandle) -> Result<(), String> {
    crate::meeting::start_meeting(&app)
}

#[tauri::command]
pub fn stop_meeting_recording(app: tauri::AppHandle, num_speakers: Option<i32>) -> Result<(), String> {
    crate::meeting::stop_meeting(&app, num_speakers)
}

#[tauri::command]
pub fn cancel_meeting_recording(app: tauri::AppHandle) -> Result<(), String> {
    crate::meeting::cancel_meeting(&app)
}

#[tauri::command]
pub fn is_meeting_recording(app: tauri::AppHandle) -> bool {
    app.state::<AppState>().is_meeting_recording.load(Ordering::SeqCst)
}

/// Wall-clock start (ms since epoch) of the current meeting recording, so a
/// view that mounts mid-meeting can compute the same elapsed time the HUD
/// shows instead of starting its own counter from 0.
#[tauri::command]
pub fn get_meeting_start_ms(app: tauri::AppHandle) -> Option<u64> {
    let state = app.state::<AppState>();
    if state.is_meeting_recording.load(Ordering::SeqCst) {
        Some(state.meeting_start_ms.load(Ordering::SeqCst))
    } else {
        None
    }
}

#[tauri::command]
pub fn get_meetings(app: tauri::AppHandle) -> Vec<db::MeetingRecord> {
    db::Db::new(&app).get_meetings()
}

#[tauri::command]
pub fn delete_meeting(app: tauri::AppHandle, id: String) -> Result<bool, String> {
    db::Db::new(&app).delete_meeting(&id).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn update_meeting(
    app: tauri::AppHandle,
    id: String,
    title: String,
    transcript: String,
) -> Result<bool, String> {
    db::Db::new(&app).update_meeting(&id, &title, &transcript).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn regenerate_meeting_summary(app: tauri::AppHandle, id: String) -> Result<(), String> {
    crate::meeting::regenerate_summary(&app, id)
}

#[tauri::command]
pub(crate) fn retry_meeting_transcription(app: tauri::AppHandle, id: String) -> Result<(), String> {
    crate::meeting::retry_transcription(&app, id)
}

#[tauri::command]
pub fn get_meeting_recording_path(app: tauri::AppHandle, id: String) -> Result<std::path::PathBuf, String> {
    let db = db::Db::new(&app);
    if db.get_meetings().iter().any(|meeting| meeting.id == id && meeting.has_recording) {
        return db.meeting_recording_path(&id).ok_or_else(|| "Recording unavailable".into());
    }
    Err("Recording unavailable".into())
}

#[tauri::command]
pub async fn export_meeting_recording(app: tauri::AppHandle, id: String) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;

    let from = get_meeting_recording_path(app.clone(), id)?;
    let Some(to) = app.dialog().file()
        .add_filter("WAV audio", &["wav"])
        .set_file_name("meeting.wav")
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let to = to.into_path().map_err(|error| error.to_string())?;
    let storage_dir = from.parent().and_then(|parent| std::fs::canonicalize(parent).ok());
    let target_dir = std::fs::canonicalize(&to).ok()
        .and_then(|target| target.parent().map(std::path::Path::to_path_buf))
        .or_else(|| to.parent().and_then(|parent| std::fs::canonicalize(parent).ok()));
    if storage_dir.is_some() && storage_dir == target_dir {
        return Err("Choose a location outside Patter’s recording storage".into());
    }
    std::fs::copy(from, to).map_err(|error| error.to_string())?;
    Ok(true)
}

#[tauri::command]
pub(crate) fn get_llm_connection(app: tauri::AppHandle) -> Result<Option<ConnectionStatus>, String> {
    Ok(db::Db::new(&app).get_connection(Endpoint::Chat)?.map(|connection| connection.status()))
}

#[tauri::command]
pub(crate) fn save_llm_connection(
    app: tauri::AppHandle,
    base_url: String,
    model: String,
    api_key: String,
    keep_key: bool,
) -> Result<ConnectionStatus, String> {
    let saved = db::Db::new(&app).save_connection(Endpoint::Chat, Connection { base_url, model, api_key }, keep_key)?;
    Ok(saved)
}

#[tauri::command]
pub(crate) fn get_asr_connection(app: tauri::AppHandle) -> Result<Option<ConnectionStatus>, String> {
    Ok(db::Db::new(&app).get_connection(Endpoint::Speech)?.map(|connection| connection.status()))
}

#[tauri::command]
pub(crate) fn save_asr_connection(
    app: tauri::AppHandle,
    base_url: String,
    model: String,
    api_key: String,
    keep_key: bool,
) -> Result<ConnectionStatus, String> {
    let saved = db::Db::new(&app).save_connection(Endpoint::Speech, Connection { base_url, model, api_key }, keep_key)?;
    crate::tray::refresh(&app);
    Ok(saved)
}

#[tauri::command]
pub(crate) async fn test_asr_connection(app: tauri::AppHandle) -> Result<(), String> {
    let connection = db::Db::new(&app).get_connection(Endpoint::Speech)?.ok_or("Save the provider first")?;
    tauri::async_runtime::spawn_blocking(move || asr::compatible::test(&connection).map_err(|error| error.to_string()))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn update_meeting_action_items(
    app: tauri::AppHandle,
    id: String,
    action_items: Vec<String>,
) -> Result<bool, String> {
    db::Db::new(&app).update_meeting_action_items(&id, action_items).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn set_hud_visible(app: tauri::AppHandle, visible: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use tauri_nspanel::ManagerExt;
        let panel = app.get_webview_panel("main").map_err(|_| "HUD panel unavailable")?;
        app.run_on_main_thread(move || {
            if visible {
                panel.show();
            } else {
                panel.hide();
            }
        })
        .map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let window = app.get_webview_window("main").ok_or("HUD window unavailable")?;
        (if visible { window.show() } else { window.hide() }).map_err(|err| err.to_string())
    }
}

#[tauri::command]
pub fn get_settings(app: tauri::AppHandle) -> db::Settings {
    app.state::<AppState>().settings.lock().unwrap().clone()
}

#[tauri::command]
pub fn update_settings(app: tauri::AppHandle, settings: db::Settings) -> Result<(), String> {
    crate::dictionary::validate_aliases(&settings.custom_prompt, &settings.dictionary_aliases)?;
    let state = app.state::<AppState>();
    
    let mut current_settings = state.settings.lock().unwrap();
    // Keep validation and activation serialized with model removal.
    crate::built_in::validate_settings(&settings)?;
    let enables_meeting_asr = settings.meeting_engine_id.as_deref() == Some(asr::compatible::ID)
        && settings.meeting_engine_id != current_settings.meeting_engine_id;
    if enables_meeting_asr || (settings.dictation_custom_asr && !current_settings.dictation_custom_asr) {
        asr::compatible::selected(&db::Db::new(&app), true)?;
    }
    let old_hotkey = current_settings.hotkey.clone();
    let old_meeting_hotkey = current_settings.meeting_hotkey.clone();
    let old_command_hotkey = current_settings.command_hotkey.clone();
    let old_hud_position = current_settings.hud_position.clone();
    
    // Apply autostart if changed
    if settings.autostart != current_settings.autostart {
        use tauri_plugin_autostart::ManagerExt;
        let autolaunch = app.autolaunch();
        if settings.autostart {
            let _ = autolaunch.enable();
        } else {
            let _ = autolaunch.disable();
        }
    }
    
    db::Db::new(&app).save_settings(&settings).map_err(|e| format!("Could not save settings: {e}"))?;
    *current_settings = settings.clone();
    
    // If hotkey changed, update global shortcut
    if old_hotkey != settings.hotkey {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;
        
        let manager = app.global_shortcut();
        if let Ok(old_shortcut) = old_hotkey.parse::<tauri_plugin_global_shortcut::Shortcut>() {
            let _ = manager.unregister(old_shortcut);
        }
        
        if let Ok(new_shortcut) = settings.hotkey.parse::<tauri_plugin_global_shortcut::Shortcut>() {
            let _ = manager.register(new_shortcut);
        }
    }

    // Same dance for the meeting hotkey, which is a second, independent
    // registration (may be empty — no hotkey bound).
    if old_meeting_hotkey != settings.meeting_hotkey {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;

        let manager = app.global_shortcut();
        if !old_meeting_hotkey.is_empty() {
            if let Ok(old_shortcut) = old_meeting_hotkey.parse::<tauri_plugin_global_shortcut::Shortcut>() {
                let _ = manager.unregister(old_shortcut);
            }
        }
        if !settings.meeting_hotkey.is_empty() {
            if let Ok(new_shortcut) = settings.meeting_hotkey.parse::<tauri_plugin_global_shortcut::Shortcut>() {
                let _ = manager.register(new_shortcut);
            }
        }
    }

    // And again for the command hotkey.
    if old_command_hotkey != settings.command_hotkey {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;

        let manager = app.global_shortcut();
        if !old_command_hotkey.is_empty() {
            if let Ok(old_shortcut) = old_command_hotkey.parse::<tauri_plugin_global_shortcut::Shortcut>() {
                let _ = manager.unregister(old_shortcut);
            }
        }
        if !settings.command_hotkey.is_empty() {
            if let Ok(new_shortcut) = settings.command_hotkey.parse::<tauri_plugin_global_shortcut::Shortcut>() {
                let _ = manager.register(new_shortcut);
            }
        }
    }

    if old_hud_position != settings.hud_position {
        if let Some(window) = app.get_webview_window("main") {
            if let Ok(Some(monitor)) = window.primary_monitor() {
                let size = monitor.size();
                let window_size = window.outer_size().unwrap_or_default();
                let multiplier = match settings.hud_position.as_str() {
                    "top" => 0.02,
                    _ => 0.90,
                };
                let y = (size.height as f64 * multiplier) as i32;
                let x = ((size.width as i32) - (window_size.width as i32)) / 2;
                let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
            }
        }
    }

    Ok(())
}

#[tauri::command]
pub fn get_microphones() -> Result<Vec<String>, String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let devices = host.input_devices().map_err(|e| e.to_string())?;
    
    let mut names = Vec::new();
    for device in devices {
        if let Ok(name) = device.name() {
            names.push(name);
        }
    }
    Ok(names)
}

#[tauri::command]
pub fn get_stats(app: tauri::AppHandle) -> db::AppStats {
    db::Db::new(&app).get_stats()
}

#[tauri::command]
pub fn get_ollama_embedding(
    app: tauri::AppHandle,
    model: String,
    prompt: String,
) -> Result<Vec<f32>, String> {
    // Same keep-alive the dictation path uses: memory facts are embedded here
    // when the user saves one, and leaving the model resident afterwards is
    // exactly what the next dictation needs.
    let keep_alive = app
        .state::<AppState>()
        .settings
        .lock()
        .unwrap()
        .ollama_keep_alive_minutes;
    crate::ollama::get_embedding(&model, &prompt, keep_alive)
}

#[tauri::command]
pub fn get_history(app: tauri::AppHandle) -> Vec<db::TranscriptionRecord> {
    db::Db::new(&app).get_history()
}

#[tauri::command]
pub fn clear_history(app: tauri::AppHandle) {
    db::Db::new(&app).clear_history()
}

#[tauri::command]
pub fn set_history_flags(app: tauri::AppHandle, id: String, favorite: Option<bool>, recovery_dismissed: Option<bool>) -> Result<(), String> {
    db::Db::new(&app).set_record_flags(&id, favorite, recovery_dismissed)?;
    let _ = app.emit("patter://db_updated", ());
    Ok(())
}

/// Dictionary terms mined from History edits, for the user to accept or reject.
/// Recomputed on demand rather than stored: history and the dictionary both
/// change underneath it, and a stale cache would keep proposing terms the user
/// already added.
#[tauri::command]
pub fn dictionary_suggestions(app: tauri::AppHandle) -> Vec<crate::learn::Suggestion> {
    let db = db::Db::new(&app);
    let settings = app.state::<AppState>().settings.lock().unwrap().clone();
    crate::learn::suggestions(
        &db.get_history(),
        &settings.custom_prompt,
        &settings.dictionary_aliases,
        &settings.dismissed_suggestions,
    )
}

/// Reject a suggestion for good. Stored by key rather than by term so a term
/// dismissed once can still be proposed if the engine starts getting it wrong
/// in some new way.
#[tauri::command]
pub fn dismiss_dictionary_suggestion(app: tauri::AppHandle, key: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut settings = state.settings.lock().unwrap();
    if !settings.dismissed_suggestions.contains(&key) {
        let mut next = settings.clone();
        next.dismissed_suggestions.push(key);
        db::Db::new(&app).save_settings(&next).map_err(|e| format!("Could not save suggestion: {e}"))?;
        *settings = next;
    }
    Ok(())
}

#[tauri::command]
pub fn delete_history_record(app: tauri::AppHandle, id: String) -> Result<bool, String> {
    Ok(db::Db::new(&app).delete_record(&id))
}

#[tauri::command]
pub fn update_history_record(app: tauri::AppHandle, id: String, text: String) -> Result<bool, String> {
    Ok(db::Db::new(&app).update_record_text(&id, &text))
}

#[tauri::command]
pub async fn export_data(app: tauri::AppHandle) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;

    let db = db::Db::new(&app);
    let backup = db::Backup {
        version: env!("CARGO_PKG_VERSION").to_string(),
        exported_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64,
        settings: db.get_settings(),
        history: db.get_history(),
        meetings: db.get_meetings(),
    };
    let json = serde_json::to_string_pretty(&backup).map_err(|e| e.to_string())?;

    let Some(file_path) = app
        .dialog()
        .file()
        .set_file_name("patter-backup.json")
        .add_filter("JSON", &["json"])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = file_path.into_path().map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
pub async fn import_data(app: tauri::AppHandle) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;

    let Some(file_path) = app
        .dialog()
        .file()
        .add_filter("JSON", &["json"])
        .blocking_pick_file()
    else {
        return Ok(false);
    };
    let path = file_path.into_path().map_err(|e| e.to_string())?;
    use std::io::Read;
    let mut json = String::new();
    std::fs::File::open(path).map_err(|e| e.to_string())?
        .take(100_000_001).read_to_string(&mut json).map_err(|e| e.to_string())?;
    if json.len() > 100_000_000 { return Err("Backup exceeds the 100 MB import limit".into()); }
    let mut backup: db::Backup = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    backup.settings.meeting_compatible_llm = false;
    backup.settings.dictation_custom_asr = false;
    if backup.settings.meeting_engine_id.as_deref() == Some(asr::compatible::ID) {
        backup.settings.meeting_engine_id = None;
    }
    if backup.settings.cleanup_provider == crate::inference::CleanupProvider::Compatible {
        backup.settings.cleanup_provider = crate::inference::CleanupProvider::Ollama;
        backup.settings.llm_cleanup_enabled = false;
    }
    crate::dictionary::validate_aliases(&backup.settings.custom_prompt, &backup.settings.dictionary_aliases)?;

    let state = app.state::<AppState>();
    let _settings = state.settings.lock().map_err(|e| e.to_string())?;
    if state.is_recording.load(Ordering::SeqCst) || state.is_meeting_recording.load(Ordering::SeqCst) {
        return Err("Stop recording before restoring a backup".into());
    }
    state.dictation_session_id.fetch_add(1, Ordering::SeqCst);
    state.meeting_session_id.fetch_add(1, Ordering::SeqCst);
    let db = db::Db::new(&app);
    db.restore_backup(&backup)?;
    db.require_restart_after_restore();
    let _ = app.emit("patter://db_updated", ());
    Ok(true)
}

#[tauri::command]
pub fn is_recording(app: tauri::AppHandle) -> bool {
    app.state::<AppState>().is_recording.load(Ordering::SeqCst)
}

#[tauri::command]
pub fn cancel_dictation(app: tauri::AppHandle) {
    recording::cancel(&app);
}

/// Build an ASR engine from a catalog id.
///
/// Shared by `set_engine`, which installs the result as the active engine, and
/// by the meeting pipeline, which may load a second one alongside it.
pub fn build_engine(
    mm: &models::registry::ModelManager,
    id: &str,
) -> Result<Box<dyn asr::ASREngine>, String> {
    mm.verify_variant(id).map_err(|e| e.to_string())?;
    match mm.get_engine_kind(id) {
        Some(models::registry::EngineKind::Whisper) => {
            let path = mm.variant_file_path(id).ok_or("Unknown engine")?;
            Ok(Box::new(
                asr::whisper::WhisperEngine::new(&path.to_string_lossy())
                    .map_err(|e| e.to_string())?,
            ))
        }
        Some(models::registry::EngineKind::Parakeet) => {
            let dir = mm.variant_dir(id).ok_or("Unknown engine")?;
            Ok(Box::new(
                asr::parakeet::ParakeetEngine::new(&dir.to_string_lossy())
                    .map_err(|e| e.to_string())?,
            ))
        }
        Some(models::registry::EngineKind::Diarization) => Err("Not an ASR engine".into()),
        None => Err("Unknown engine".into()),
    }
}

#[tauri::command]
pub fn set_engine(app: tauri::AppHandle, id: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let db = db::Db::new(&app);
    let custom = id == asr::compatible::ID;
    let engine = if custom {
        asr::compatible::selected(&db, true)?;
        None
    } else {
        Some(build_engine(&state.model_manager, &id)?)
    };
    {
        let mut settings = state.settings.lock().unwrap();
        let mut next = settings.clone();
        next.dictation_custom_asr = custom;
        if !custom { next.active_engine_id = Some(id.clone()); }
        db.save_settings(&next).map_err(|error| error.to_string())?;
        if let Some(engine) = engine {
            *state.engine.lock().unwrap() = Some(engine);
            *state.active_engine_id.lock().unwrap() = Some(id);
        }
        *settings = next;
    }
    crate::tray::refresh(&app);
    let _ = app.emit("patter://speech_model_changed", ());
    Ok(())
}

#[tauri::command]
pub fn get_active_engine(app: tauri::AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    if state.settings.lock().unwrap().dictation_custom_asr {
        return Some(asr::compatible::ID.into());
    }
    let active = state.active_engine_id.lock().unwrap().clone();
    active
}

#[cfg(target_os = "macos")]
pub fn activate_app() {
    use objc2_app_kit::NSApplication;
    use objc2_foundation::MainThreadMarker;
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        app.activate();
    }
}

#[cfg(not(target_os = "macos"))]
pub fn activate_app() {}

#[tauri::command]
pub fn open_dashboard(app: tauri::AppHandle) -> Result<(), String> {
    // Menubar app normally hides from the Dock; show while the dashboard is
    // open (reverted on window destroy in main.rs).
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    // Re-apply after the Dock tile exists — a set made under Accessory can be dropped.
    apply_dock_icon();
    activate_app();

    if let Some(window) = app.get_webview_window("dashboard") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    } else {
        #[allow(unused_mut)]
        let mut builder = tauri::WebviewWindowBuilder::new(&app, "dashboard", WebviewUrl::App("dashboard.html".into()))
            .title("Patter Dashboard")
            .inner_size(800.0, 600.0)
            // Below this the sidebar and the two-column content stop coexisting.
            .min_inner_size(720.0, 520.0)
            .transparent(true);

        #[cfg(target_os = "macos")]
        {
            builder = builder
                .title_bar_style(tauri::TitleBarStyle::Overlay)
                .hidden_title(true);
        }

        let window = builder.build().map_err(|e| e.to_string())?;

        // Restore and save explicitly rather than relying on the plugin's own
        // hooks. The dashboard is created on demand and closed with Cmd+W while
        // the app keeps running in the tray, so the process may never emit the
        // exit event the automatic save waits for — nothing was ever written,
        // and every open fell back to the 800x600 default.
        let _ = window.restore_state(StateFlags::all());

        let save_handle = app.clone();
        window.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                let _ = save_handle.save_window_state(StateFlags::all());
            }
        });

        #[cfg(target_os = "macos")]
        let _ = apply_vibrancy(&window, NSVisualEffectMaterial::UnderWindowBackground, None, None);

        let _ = window.show();
        let _ = window.set_focus();
    }
    Ok(())
}

#[tauri::command]
pub fn accessibility_trusted() -> bool {
    crate::paste::accessibility_trusted()
}

#[tauri::command]
pub fn open_accessibility_settings() -> Result<(), String> {
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn get_permission_status() -> crate::permissions::PermissionStatus {
    crate::permissions::get_status()
}

#[tauri::command]
pub fn request_accessibility_permission() -> bool {
    crate::permissions::request_accessibility_permission()
}

#[tauri::command]
pub fn request_input_monitoring_permission() -> bool {
    crate::permissions::request_input_monitoring_permission()
}

#[tauri::command]
pub fn open_input_monitoring_settings() -> Result<(), String> {
    crate::permissions::open_input_monitoring_settings()
}

#[tauri::command]
pub fn open_microphone_settings() -> Result<(), String> {
    crate::permissions::open_microphone_settings()
}

#[tauri::command]
pub fn request_microphone_permission() -> bool {
    crate::permissions::request_microphone_permission()
}

#[tauri::command]
pub fn open_notification_settings() -> Result<(), String> {
    crate::permissions::open_notification_settings()
}

#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) {
    app.restart();
}

#[tauri::command]
pub async fn check_update(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_updater::UpdaterExt;
    let updater = app.updater().map_err(|e| e.to_string())?;
    Ok(updater
        .check()
        .await
        .map_err(|e| e.to_string())?
        .map(|u| u.version))
}

#[tauri::command]
pub async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("No update available")?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Dev runs a bare binary with no .app bundle, so the Dock shows the generic
/// exec icon; set it explicitly. Harmless in release (bundle icon wins).
/// Called at startup and again when the Dock presence appears, because a set
/// made while the policy is Accessory can be dropped.
#[cfg(target_os = "macos")]
pub fn apply_dock_icon() {
    use objc2::AllocAnyThread;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{MainThreadMarker, NSData};
    if let Some(mtm) = MainThreadMarker::new() {
        let data = NSData::with_bytes(include_bytes!("../icons/icon.png"));
        if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
            unsafe {
                NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&img));
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub fn apply_dock_icon() {}

#[tauri::command]
#[cfg(target_os = "macos")]
pub async fn get_app_icon(app_name: String) -> Result<Vec<u8>, String> {
    use std::process::Command;
    use std::fs;

    let safe_name: String = app_name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    
    if safe_name.is_empty() {
        return Err("Invalid app name".to_string());
    }

    let cache_dir = std::env::temp_dir().join("patter_icons");
    let _ = fs::create_dir_all(&cache_dir);
    let cache_path = cache_dir.join(format!("{}.png", safe_name));

    if cache_path.exists() {
        if let Ok(bytes) = fs::read(&cache_path) {
            return Ok(bytes);
        }
    }

    let mdfind_query = format!("kMDItemKind == 'Application' && (kMDItemFSName == '*{}*.app'cd || kMDItemAlternateNames == '*{}*.app'cd)", app_name, app_name);
    let output = Command::new("mdfind")
        .arg(&mdfind_query)
        .output()
        .map_err(|e| e.to_string())?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let app_path = stdout.lines().next().ok_or("App not found")?;

    let info_plist_path = format!("{}/Contents/Info.plist", app_path);
    
    let plist_output = Command::new("/usr/libexec/PlistBuddy")
        .arg("-c")
        .arg("Print :CFBundleIconFile")
        .arg(&info_plist_path)
        .output()
        .map_err(|e| e.to_string())?;
    
    let mut icon_name = String::from_utf8_lossy(&plist_output.stdout).trim().to_string();
    if icon_name.is_empty() {
        icon_name = "AppIcon".to_string();
    }
    if !icon_name.ends_with(".icns") {
        icon_name.push_str(".icns");
    }

    let icns_path = format!("{}/Contents/Resources/{}", app_path, icon_name);

    let sips_output = Command::new("sips")
        .arg("-Z")
        .arg("128")
        .arg("-s")
        .arg("format")
        .arg("png")
        .arg(&icns_path)
        .arg("--out")
        .arg(&cache_path)
        .output()
        .map_err(|e| e.to_string())?;

    if !sips_output.status.success() {
        return Err("Failed to extract icon".to_string());
    }

    if let Ok(bytes) = fs::read(&cache_path) {
        return Ok(bytes);
    }

    Err("Could not read generated png".to_string())
}

#[tauri::command]
#[cfg(not(target_os = "macos"))]
pub async fn get_app_icon(_app_name: String) -> Result<Vec<u8>, String> {
    // TODO: Implement Windows icon extraction using ExtractIconEx / GetForegroundWindow
    Err("Not implemented on Windows".to_string())
}

#[tauri::command]
pub async fn built_in_status(model: crate::inference::BuiltInModel) -> Result<crate::built_in::Status, String> {
    tauri::async_runtime::spawn_blocking(move || crate::built_in::status(model)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn install_built_in_model(model: crate::inference::BuiltInModel) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || crate::built_in::install(model)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn delete_built_in_model(app: tauri::AppHandle, model: crate::inference::BuiltInModel) -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let settings = state.settings.lock().map_err(|e| e.to_string())?;
        crate::built_in::remove(model, &settings)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn test_built_in_cleanup(app: tauri::AppHandle, text: String, app_name: Option<String>, model: Option<crate::inference::BuiltInModel>) -> Result<String, String> {
    if text.trim().is_empty() || text.len() > 128000 {
        return Err("Enter a sample between 1 and 128,000 bytes".into());
    }
    let mut settings = app.state::<AppState>().settings.lock().unwrap().clone();
    settings.cleanup_provider = crate::inference::CleanupProvider::BuiltIn;
    if let Some(model) = model { settings.built_in_model = model; }
    tauri::async_runtime::spawn_blocking(move || {
        let text = crate::dictionary::apply(&text, &settings.custom_prompt, &settings.dictionary_aliases);
        crate::inference::cleanup(&db::Db::new(&app), &settings, &text, None, app_name.as_deref(), |_| {}, || false)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn enable_built_in_model(app: tauri::AppHandle, model: Option<crate::inference::BuiltInModel>, source: Option<String>) -> Result<db::Settings, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let model = model.unwrap_or_default();
        let status = crate::built_in::status(model)?;
        if !status.supported { return Err("Built-in cleanup requires Apple Silicon and macOS 14 or newer".into()); }
        if !status.runtime_ready { return Err("The built-in runtime is missing. Reinstall Patter and retry.".into()); }
        if !status.installed { crate::built_in::install_from(model, source.as_deref().map(std::path::Path::new))?; }
        // Load the actual local model before enabling; settings stay unchanged on failure.
        let mut probe = db::Settings::default();
        probe.language = "en".into();
        probe.built_in_model = model;
        crate::built_in::cleanup(&probe, "", None, None, |_| {}, || false)?;
        let state = app.state::<AppState>();
        let mut current = state.settings.lock().map_err(|e| e.to_string())?;
        let mut next = current.clone();
        next.cleanup_provider = crate::inference::CleanupProvider::BuiltIn;
        next.built_in_model = model;
        next.language = "en".into();
        next.llm_cleanup_enabled = true;
        crate::built_in::validate_settings(&next)?;
        db::Db::new(&app).save_settings(&next).map_err(|e| format!("Could not save built-in setup: {e}"))?;
        *current = next.clone();
        Ok(next)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn check_nano_update() -> Result<crate::built_in::updates::Check, String> {
    tauri::async_runtime::spawn_blocking(crate::built_in::updates::check).await.map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn install_nano_update(version: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || crate::built_in::updates::install(Some(version))).await.map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn rollback_nano_update() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(crate::built_in::updates::rollback).await.map_err(|e| e.to_string())?
}
