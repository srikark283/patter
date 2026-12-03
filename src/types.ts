export interface AppStats {
  total_words: number;
  time_saved_seconds: number;
  transcriptions_count: number;
}

export interface TranscriptionRecord {
  id: string;
  timestamp_ms: number;
  text: string;
  duration_seconds: number;
  words: number;
  transcribe_ms: number;
  /** 0 when LLM cleanup is off. */
  cleanup_ms: number;
  /** Hotkey release to text-in-app. 0 on records predating the field. */
  total_ms: number;
  app_name?: string | null;
  favorite?: boolean;
  output_status?: "dispatched" | "copied" | "failed" | null;
  recovery_dismissed?: boolean;
}

export interface MeetingRecord {
  id: string;
  timestamp_ms: number;
  title: string;
  duration_seconds: number;
  has_recording?: boolean;
  transcript: string;
  summary: string;
  minutes: string[];
  decisions: string[];
  action_items: string[];
}
