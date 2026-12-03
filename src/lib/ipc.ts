import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppStats, TranscriptionRecord, MeetingRecord } from "../types";

export interface AppProfile {
  app: string;
  prompt: string;
}

export interface Settings {
  hotkey: string;
  meeting_hotkey: string;
  command_hotkey: string;
  command_phrase: string;
  microphone: string | null;
  output_mode: string;
  custom_prompt: string;
  dictionary_aliases: Record<string, string[]>;
  autostart: boolean;
  language: string;
  silence_timeout_ms: number;
  llm_cleanup_enabled: boolean;
  cleanup_provider: "ollama" | "built_in" | "compatible";
  built_in_model: "patter-1-nano" | "patter-1-mini" | "patter-1-omni";
  ollama_model: string | null;
  meeting_ollama_model: string | null;
  meeting_compatible_llm?: boolean;
  meeting_engine_id: string | null;
  dictation_custom_asr?: boolean;
  ollama_keep_alive_minutes: number;
  trim_silence: boolean;
  whisper_mode: boolean;
  hud_position: string;
  play_sounds: boolean;
  sound_theme: string;
  onboarding_done: boolean;
  push_to_talk: boolean;
  diarize_meetings: boolean;
  meeting_provider_speakers?: boolean;
  meeting_diarized_json?: boolean;
  app_profiles: AppProfile[];
  auto_update: boolean;
  snippets: Snippet[];
  memories: MemoryFact[];
  dismissed_suggestions: string[];
  embedding_model?: string;
}

export interface Snippet {
  trigger: string;
  content: string;
}

export interface MemoryFact {
  id: string;
  content: string;
  embedding?: number[];
}

export function getStats() {
  return invoke<AppStats>("get_stats");
}

export function getHistory() {
  return invoke<TranscriptionRecord[]>("get_history");
}

export function setHistoryFlags(id: string, flags: { favorite?: boolean; recoveryDismissed?: boolean }) {
  return invoke<void>("set_history_flags", { id, favorite: flags.favorite ?? null, recoveryDismissed: flags.recoveryDismissed ?? null });
}

export async function clearHistory(): Promise<void> {
  return invoke("clear_history");
}

export function getEmbedding(model: string, prompt: string): Promise<number[]> {
  return invoke<number[]>("get_ollama_embedding", { model, prompt });
}

export async function deleteHistoryRecord(id: string): Promise<boolean> {
  return invoke("delete_history_record", { id });
}

export async function updateHistoryRecord(id: string, text: string): Promise<boolean> {
  return invoke("update_history_record", { id, text });
}

export function isRecording() {
  return invoke<boolean>("is_recording");
}

export function downloadModel(id: string) {
  return invoke<void>("download_model", { id });
}

export function deleteModel(id: string) {
  return invoke<void>("delete_model", { id });
}

export function setEngine(id: string) {
  return invoke<void>("set_engine", { id });
}

export function getActiveEngine() {
  return invoke<string | null>("get_active_engine");
}

export function startMeetingRecording() {
  return invoke<void>("start_meeting_recording");
}

export function stopMeetingRecording(numSpeakers?: number) {
  return invoke<void>("stop_meeting_recording", { numSpeakers: numSpeakers ?? null });
}

export function cancelMeetingRecording() {
  return invoke<void>("cancel_meeting_recording");
}

export function isMeetingRecording() {
  return invoke<boolean>("is_meeting_recording");
}

/** Ms-since-epoch the current meeting recording started, or null if none is active. */
export function getMeetingStartMs() {
  return invoke<number | null>("get_meeting_start_ms");
}

export function getMeetings() {
  return invoke<MeetingRecord[]>("get_meetings");
}

export function retryMeetingTranscription(id: string) {
  return invoke<void>("retry_meeting_transcription", { id });
}

export function getMeetingRecordingPath(id: string) {
  return invoke<string>("get_meeting_recording_path", { id });
}

export function exportMeetingRecording(id: string) {
  return invoke<boolean>("export_meeting_recording", { id });
}

export type ProviderConnection = { base_url: string; model: string; has_api_key: boolean };
export type LlmConnection = ProviderConnection;

export const CUSTOM_ASR_ID = "custom-asr";

export function getAsrConnection() {
  return invoke<ProviderConnection | null>("get_asr_connection");
}

export function saveAsrConnection(baseUrl: string, model: string, apiKey: string, keepKey: boolean) {
  return invoke<ProviderConnection>("save_asr_connection", { baseUrl, model, apiKey, keepKey });
}

export function testAsrConnection() {
  return invoke<void>("test_asr_connection");
}

export const onSpeechModelChanged = (callback: () => void) =>
  listen("patter://speech_model_changed", callback);

export const onAsrError = (callback: (message: string) => void) =>
  listen<string>("patter://asr_error", event => callback(event.payload));

export function getLlmConnection() {
  return invoke<LlmConnection | null>("get_llm_connection");
}

export async function saveLlmConnection(baseUrl: string, model: string, apiKey: string, keepKey: boolean) {
  const connection = await invoke<LlmConnection>("save_llm_connection", { baseUrl, model, apiKey, keepKey });
  window.dispatchEvent(new Event("patter:settings-changed"));
  return connection;
}

export function deleteMeeting(id: string) {
  return invoke<boolean>("delete_meeting", { id });
}

export function updateMeeting(id: string, title: string, transcript: string) {
  return invoke<boolean>("update_meeting", { id, title, transcript });
}

export async function updateMeetingActionItems(id: string, actionItems: string[]): Promise<boolean> {
  return invoke<boolean>("update_meeting_action_items", { id, actionItems });
}

export async function regenerateMeetingSummary(id: string): Promise<void> {
  return invoke<void>("regenerate_meeting_summary", { id });
}

export function listOllamaModels() {
  return invoke<string[]>("list_ollama_models");
}

export function getSettings() {
  return invoke<Settings>("get_settings");
}

export async function updateSettings(settings: Settings) {
  await invoke<void>("update_settings", { settings });
  window.dispatchEvent(new Event("patter:settings-changed"));
}

export function onSettingsChanged(callback: () => void) {
  window.addEventListener("patter:settings-changed", callback);
  return () => window.removeEventListener("patter:settings-changed", callback);
}

export function getMicrophones() {
  return invoke<string[]>("get_microphones");
}

export function onDownloadProgress(callback: (id: string, pct: number) => void) {
  return listen<{ id: string; pct: number }>("download_progress", (event) =>
    callback(event.payload.id, event.payload.pct * 100)
  );
}

export function isModelDownloaded(id: string) {
  return invoke<boolean>("is_model_downloaded", { id });
}

export type ModelState = "missing" | "partial" | "complete";

/// [id, state, strayBytes] per catalog model. `partial` means bytes are on disk
/// that don't add up — an interrupted download, occupying space while reading
/// as "not downloaded" everywhere else.
export function getModelStates() {
  return invoke<[string, ModelState, number][]>("get_model_states");
}

export function onDbUpdated(callback: () => void) {
  return listen("patter://db_updated", () => callback());
}

export function onHudState(callback: (state: string) => void) {
  return listen<string>("patter://state", (event) => callback(event.payload));
}

export function setHudVisible(visible: boolean) {
  return invoke<void>("set_hud_visible", { visible });
}

export function onMeetingState(callback: (state: string) => void) {
  return listen<string>("patter://meeting_state", (event) => callback(event.payload));
}

export function onMeetingInput(callback: (db: number) => void) {
  return listen<number>("patter://meeting_input_db", event => callback(event.payload));
}

export function onLevels(callback: (levels: number[]) => void) {
  return listen<number[]>("levels", (event) => callback(event.payload));
}

export function cancelDictation() {
  return invoke<void>("cancel_dictation");
}

export function accessibilityTrusted() {
  return invoke<boolean>("accessibility_trusted");
}

export function openAccessibilitySettings() {
  return invoke<void>("open_accessibility_settings");
}

export function onAccessibilityMissing(callback: () => void) {
  return listen("patter://accessibility_missing", () => callback());
}

export interface PermissionStatus {
  accessibility: boolean;
  input_monitoring: boolean;
  microphone: boolean;
}

export function getPermissionStatus() {
  return invoke<PermissionStatus>("get_permission_status");
}

export function requestAccessibilityPermission() {
  return invoke<boolean>("request_accessibility_permission");
}

export function openInputMonitoringSettings() {
  return invoke<void>("open_input_monitoring_settings");
}

export function requestInputMonitoringPermission() {
  return invoke<boolean>("request_input_monitoring_permission");
}

export function openMicrophoneSettings() {
  return invoke<void>("open_microphone_settings");
}

export function requestMicrophonePermission() {
  return invoke<boolean>("request_microphone_permission");
}

export function openNotificationSettings() {
  return invoke<void>("open_notification_settings");
}

export function onNavigate(callback: (tab: string) => void) {
  return listen<string>("patter://navigate", (event) => callback(event.payload));
}

export function onUpdateAvailable(callback: (version: string) => void) {
  return listen<string>("patter://update_available", (event) => callback(event.payload));
}

export function checkUpdate() {
  return invoke<string | null>("check_update");
}

export function installUpdate() {
  return invoke<void>("install_update");
}

export function restartApp() {
  return invoke<void>("restart_app");
}

/** Opens a native save dialog; resolves false if the user cancels. */
export function exportData() {
  return invoke<boolean>("export_data");
}

/** Opens a native file-picker dialog; resolves false if the user cancels. */
export function importData() {
  return invoke<boolean>("import_data");
}

/** A dictionary term mined from History edits, awaiting the user's approval. */
export interface DictionarySuggestion {
  term: string;
  replaces: string[];
  count: number;
  key: string;
}

export function dictionarySuggestions() {
  return invoke<DictionarySuggestion[]>("dictionary_suggestions");
}

export function dismissDictionarySuggestion(key: string) {
  return invoke<void>("dismiss_dictionary_suggestion", { key });
}


export const onCleanupError = (callback: (message: string) => void) =>
  listen<string>("patter://error", event => callback(event.payload));

export interface NanoUpdate { current_version: string; latest_version: string; update_available: boolean; download_bytes: number; }
export const checkNanoUpdate = () => invoke<NanoUpdate>("check_nano_update");
export const installNanoUpdate = (version: string) => invoke<void>("install_nano_update", { version });
export const rollbackNanoUpdate = () => invoke<void>("rollback_nano_update");

export interface BuiltInStatus {
  version: string | null;
  previous_version: string | null;
  supported: boolean;
  installed: boolean;
  runtime_ready: boolean;
  downloading: boolean;
  progress: number;
  download_bytes: number;
  storage_bytes: number;
  downloading_model: Settings["built_in_model"] | null;
}
export const getBuiltInStatus = (model: Settings["built_in_model"]) => invoke<BuiltInStatus>("built_in_status", { model });
export const deleteBuiltInModel = (model: Settings["built_in_model"]) => invoke<number>("delete_built_in_model", { model });
export const installBuiltInModel = (model: Settings["built_in_model"]) => invoke<void>("install_built_in_model", { model });
export const builtInModelName = (model: Settings["built_in_model"]) => model;
export const testBuiltInCleanup = (text: string, appName: string | null = null, model?: Settings["built_in_model"]) => invoke<string>("test_built_in_cleanup", { text, appName, model });

export const enableBuiltInModel = async (model: Settings["built_in_model"], source?: string) => {
  const settings = await invoke<Settings>("enable_built_in_model", { model, source });
  window.dispatchEvent(new Event("patter:settings-changed"));
  return settings;
};
