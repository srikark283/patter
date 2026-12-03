use super::{split_point, SAMPLE_RATE};
use crate::compatible_llm::{Connection, Endpoint};
use crate::db::Db;
use anyhow::{anyhow, bail, Result};
use reqwest::blocking::multipart::{Form, Part};
use std::time::Duration;

pub(crate) const ID: &str = "custom-asr";
// 10 minutes of 16 kHz PCM16 is 19.2 MB, leaving room under a 25 MB upload cap.
const MAX_CHUNK: usize = 600 * SAMPLE_RATE;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpeakerResponse {
    Off,
    ProviderDefault,
    DiarizedJson,
}

pub(crate) fn selected(db: &Db, use_custom: bool) -> Result<Option<Connection>, String> {
    if use_custom {
        db.get_connection(Endpoint::Speech)?
            .map(Some)
            .ok_or_else(|| "Set up Custom speech provider in Speech Models".into())
    } else {
        Ok(None)
    }
}

pub(crate) fn transcribe(
    connection: &Connection,
    audio: &[f32],
    language: &str,
    cancelled: impl Fn() -> bool,
) -> Result<String> {
    transcribe_audio(connection, audio, language, SpeakerResponse::Off, cancelled)
        .map(|result| result.0)
}

pub(crate) fn transcribe_audio(
    connection: &Connection,
    audio: &[f32],
    language: &str,
    speakers: SpeakerResponse,
    cancelled: impl Fn() -> bool,
) -> Result<(String, bool)> {
    let speaker_labels = speakers != SpeakerResponse::Off;
    let mut offset = 0;
    let mut chunks = Vec::new();
    let mut speaker_count = 0;
    while offset < audio.len() {
        if cancelled() {
            bail!("Transcription cancelled");
        }
        let end = split_point(audio, offset, MAX_CHUNK);
        let response = upload(
            connection,
            &audio[offset..end],
            language,
            speakers,
            Duration::from_secs(if speaker_labels { 300 } else { 90 }),
        )?;
        let chunk = response.render(
            speaker_labels,
            offset as f64 / SAMPLE_RATE as f64,
            &mut speaker_count,
        );
        if !chunk.is_empty() {
            chunks.push(chunk);
        }
        offset = end;
    }
    Ok((
        chunks.join(if speaker_labels { "\n" } else { " " }),
        speaker_count > 0,
    ))
}

#[derive(serde::Deserialize)]
struct Segment {
    #[serde(rename = "Content", alias = "content", alias = "text")]
    text: String,
    #[serde(default, rename = "Start", alias = "start")]
    start: Option<f64>,
    #[serde(default, rename = "Speaker", alias = "speaker", alias = "speaker_id")]
    speaker: Option<serde_json::Value>,
}

enum Transcript {
    Text(String),
    Segments(Vec<Segment>),
}

fn speech_text(text: &str) -> &str {
    let text = text.trim();
    if text.eq_ignore_ascii_case("[silence]") {
        ""
    } else {
        text
    }
}

impl Transcript {
    fn parse(value: serde_json::Value) -> Result<Self> {
        use serde_json::Value;
        if let Some(items) = value
            .get("segments")
            .filter(|items| items.is_array())
            .cloned()
        {
            if let Ok(segments) = serde_json::from_value::<Vec<Segment>>(items) {
                if !segments.is_empty() || value.get("text").is_none() {
                    return Ok(Self::Segments(segments));
                }
            }
        }
        match value {
            Value::Array(_) => Ok(Self::Segments(serde_json::from_value(value).map_err(
                |_| anyhow!("Speech provider returned invalid transcription segments"),
            )?)),
            value => {
                let text = value
                    .as_str()
                    .or_else(|| value.get("text").and_then(Value::as_str))
                    .ok_or_else(|| {
                        anyhow!("Speech provider must return transcription text or segments")
                    })?;
                let trimmed = text.trim();
                let candidate = trimmed
                    .strip_prefix("```json")
                    .or_else(|| trimmed.strip_prefix("```"))
                    .and_then(|text| text.strip_suffix("```"))
                    .unwrap_or(trimmed);
                if let Ok(segments) = serde_json::from_str::<Vec<Segment>>(candidate) {
                    return Ok(Self::Segments(segments));
                }
                Ok(Self::Text(speech_text(text).to_string()))
            }
        }
    }

    fn render(self, labels: bool, offset: f64, speaker_count: &mut usize) -> String {
        let segments = match self {
            Self::Text(text) => return text,
            Self::Segments(segments) => segments,
        };
        let mut seen = std::collections::HashMap::new();
        let mut lines = Vec::new();
        for segment in segments {
            let text = speech_text(&segment.text);
            if text.is_empty() {
                continue;
            }
            if labels {
                if let (Some(start), Some(speaker)) = (segment.start, segment.speaker) {
                    if start.is_finite()
                        && start >= 0.0
                        && (speaker.is_string() || speaker.is_number())
                    {
                        let number = seen.entry(speaker.to_string()).or_insert_with(|| {
                            *speaker_count += 1;
                            *speaker_count
                        });
                        let timestamp = crate::diarize::fmt_ts(start + offset);
                        lines.push(format!(
                            "[{timestamp}] Speaker {number}: {}",
                            text.split_whitespace().collect::<Vec<_>>().join(" ")
                        ));
                        continue;
                    }
                }
            }
            lines.push(text.to_string());
        }
        lines.join(if labels { "\n" } else { " " })
    }
}

pub(crate) fn test(connection: &Connection) -> Result<()> {
    // Synthetic silence verifies the upload and JSON contract without recording the user.
    upload(
        connection,
        &[0.0; SAMPLE_RATE],
        "auto",
        SpeakerResponse::Off,
        Duration::from_secs(20),
    )?;
    Ok(())
}

fn upload(
    connection: &Connection,
    audio: &[f32],
    language: &str,
    speakers: SpeakerResponse,
    timeout: Duration,
) -> Result<Transcript> {
    let mut wav = Vec::with_capacity(44 + audio.len() * 2);
    crate::meeting_audio::write_pcm(&mut wav, audio)?;
    let part = Part::bytes(wav)
        .file_name("recording.wav")
        .mime_str("audio/wav")?;
    let elevenlabs = connection.is_elevenlabs_speech();
    let speaker_labels = speakers != SpeakerResponse::Off;
    let request_diarized_json = !elevenlabs && speakers == SpeakerResponse::DiarizedJson;
    let mut form = Form::new()
        .text(
            if elevenlabs { "model_id" } else { "model" },
            connection.model.clone(),
        )
        .part("file", part);
    if elevenlabs {
        form = form
            .text("tag_audio_events", "false")
            .text("diarize", speaker_labels.to_string())
            .text(
                "timestamps_granularity",
                if speaker_labels { "word" } else { "none" },
            );
    } else if request_diarized_json {
        form = form
            .text("response_format", "diarized_json")
            .text("chunking_strategy", "auto");
    }
    // Whisper's language picker also includes dialect codes outside ISO 639-1.
    if language.len() == 2 && language.bytes().all(|b| b.is_ascii_lowercase()) && language != "jw" {
        form = form.text(
            if elevenlabs {
                "language_code"
            } else {
                "language"
            },
            language.to_string(),
        );
    }
    let response = connection
        .request(Endpoint::Speech, timeout)
        .map_err(|error| anyhow!(error))?
        .multipart(form)
        .send()
        .map_err(|error| {
            anyhow!(if error.is_timeout() {
                "Speech provider timed out"
            } else {
                "Could not reach the speech provider"
            })
        })?;
    match response.status().as_u16() {
        200..=299 => {}
        401 | 403 => {
            bail!("Speech provider rejected access. Check your API key and model permissions.")
        }
        404 => bail!("Speech endpoint or model not found. Check the base URL and model ID."),
        400 | 422 if request_diarized_json => bail!("The speech provider rejected diarized JSON. Check that the model supports it or choose a different speaker-label mode."),
        413 => bail!("Speech provider rejected the audio size."),
        429 => bail!("Speech provider rate limit reached. Try again later."),
        status => bail!("Speech provider returned HTTP {status}"),
    }
    let result: serde_json::Value = response
        .json()
        .map_err(|_| anyhow!("Speech provider returned invalid JSON"))?;
    if elevenlabs && speaker_labels {
        let segments = elevenlabs_turns(result.get("words"));
        if !segments.is_empty() {
            return Ok(Transcript::Segments(segments));
        }
    }
    Transcript::parse(result)
}

fn elevenlabs_turns(words: Option<&serde_json::Value>) -> Vec<Segment> {
    let Some(words) = words.and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut turns: Vec<Segment> = Vec::new();
    for word in words {
        let Some(text) = word.get("text").and_then(serde_json::Value::as_str) else {
            continue;
        };
        match word.get("type").and_then(serde_json::Value::as_str) {
            Some("spacing") => {
                if let Some(turn) = turns.last_mut() {
                    turn.text.push_str(text);
                }
            }
            Some("word") => {
                let speaker = word
                    .get("speaker_id")
                    .filter(|speaker| speaker.is_string())
                    .cloned();
                if let Some(turn) = turns.last_mut().filter(|turn| turn.speaker == speaker) {
                    turn.text.push_str(text);
                } else {
                    turns.push(Segment {
                        text: text.to_string(),
                        start: word.get("start").and_then(serde_json::Value::as_f64),
                        speaker,
                    });
                }
            }
            _ => {}
        }
    }
    if turns.iter().any(|turn| turn.speaker.is_some()) {
        turns
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn elevenlabs_word_timings_render_as_speaker_turns() {
        let words = serde_json::json!([
            {"text":"Happy","start":1.2,"type":"word","speaker_id":"speaker_0"},
            {"text":" ","type":"spacing"},
            {"text":"hacking.","start":1.4,"type":"word","speaker_id":"speaker_0"},
            {"text":"Thanks.","start":3.1,"type":"word","speaker_id":"speaker_1"}
        ]);
        let transcript = Transcript::Segments(elevenlabs_turns(Some(&words)));
        assert_eq!(
            transcript.render(true, 0.0, &mut 0),
            "[00:01] Speaker 1: Happy hacking.\n[00:03] Speaker 2: Thanks."
        );
    }

    #[test]
    fn parses_vibevoice_segments_in_a_text_field() {
        let fixture = serde_json::json!({"text": r#"[{"Start":0,"End":1.97,"Speaker":0,"Content":"These controllers."},{"Start":2,"Speaker":1,"Content":"[Silence]"},{"Start":3,"Speaker":0,"Content":"Happy hacking."}]"#});
        assert_eq!(
            Transcript::parse(fixture.clone())
                .unwrap()
                .render(false, 0.0, &mut 0),
            "These controllers. Happy hacking."
        );
        assert_eq!(
            Transcript::parse(fixture)
                .unwrap()
                .render(true, 62.5, &mut 0),
            "[01:02] Speaker 1: These controllers.\n[01:05] Speaker 1: Happy hacking."
        );
    }

    #[test]
    fn handles_structured_and_plain_responses_without_inventing_labels() {
        let raw = serde_json::json!({"segments":[{"start":3,"speaker":"A","text":"One"},{"start":4,"speaker":"B","text":"Two"}]});
        let mut speakers = 0;
        assert_eq!(
            Transcript::parse(raw.clone())
                .unwrap()
                .render(true, 0.0, &mut speakers),
            "[00:03] Speaker 1: One\n[00:04] Speaker 2: Two"
        );
        assert_eq!(
            Transcript::parse(raw)
                .unwrap()
                .render(true, 60.0, &mut speakers),
            "[01:03] Speaker 3: One\n[01:04] Speaker 4: Two"
        );
        assert_eq!(
            Transcript::parse(serde_json::json!({"text":"Keep plain speech."}))
                .unwrap()
                .render(true, 0.0, &mut 0),
            "Keep plain speech."
        );
    }

    #[test]
    fn posts_pcm_wav_to_the_transcription_endpoint() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!(
            "http://{}/v1/audio/transcriptions/",
            listener.local_addr().unwrap()
        );
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            assert_eq!(request.trim_end(), "POST /v1/audio/transcriptions HTTP/1.1");
            let mut length = 0;
            let mut authorization = String::new();
            for line in reader.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                let (name, value) = line.split_once(':').unwrap();
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap();
                }
                if name.eq_ignore_ascii_case("authorization") {
                    authorization = value.trim().into();
                }
            }
            assert_eq!(authorization, "Bearer asr-test-key");
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let headers = String::from_utf8_lossy(&body);
            assert!(headers.contains("name=\"model\"\r\n\r\nfixture-model"));
            assert!(headers.contains("name=\"language\"\r\n\r\nfr"));
            assert!(
                headers.contains("Content-Type: audio/wav")
                    || headers.contains("content-type: audio/wav")
            );
            let riff = body.windows(4).position(|bytes| bytes == b"RIFF").unwrap();
            let wave = &body[riff..];
            assert_eq!(&wave[8..16], b"WAVEfmt ");
            assert_eq!(u32::from_le_bytes(wave[24..28].try_into().unwrap()), 16_000);
            assert_eq!(u32::from_le_bytes(wave[40..44].try_into().unwrap()), 8);
            assert!(headers.contains("name=\"response_format\"\r\n\r\ndiarized_json"));
            assert!(headers.contains("name=\"chunking_strategy\"\r\n\r\nauto"));
            let reply = r#"{"text":"Bonjour à tous","segments":[{"speaker_id":0,"start":0.0,"end":0.00025,"text":"Bonjour à tous"}]}"#;
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        });
        let mut connection = Connection {
            base_url,
            model: "fixture-model".into(),
            api_key: "asr-test-key".into(),
        };
        connection.normalize(Endpoint::Speech).unwrap();
        let transcript = transcribe_audio(
            &connection,
            &[0.0, 0.25, -0.25, 0.0],
            "fr",
            SpeakerResponse::DiarizedJson,
            || false,
        );
        server.join().unwrap();
        assert_eq!(
            transcript.unwrap(),
            ("[00:00] Speaker 1: Bonjour à tous".into(), true)
        );
    }

    #[test]
    fn cancelled_transcription_skips_the_request() {
        let connection = Connection {
            base_url: String::new(),
            model: "fixture".into(),
            api_key: String::new(),
        };
        assert_eq!(
            transcribe(&connection, &[0.0], "auto", || true)
                .unwrap_err()
                .to_string(),
            "Transcription cancelled"
        );
    }
}
