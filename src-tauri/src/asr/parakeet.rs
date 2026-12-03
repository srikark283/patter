use super::{split_point, ASREngine};
use anyhow::Result;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig};

const SAMPLE_RATE: usize = 16_000;
/// Parakeet's FastConformer encoder uses full self-attention, so peak memory
/// grows ~O(T^2): a 40-minute meeting in one pass needs tens of GB. Decode in
/// bounded chunks instead. 60s matches the VAD's max_speech_duration.
const MAX_CHUNK: usize = 60 * SAMPLE_RATE;
pub struct ParakeetEngine {
    recognizer: OfflineRecognizer,
}

impl ParakeetEngine {
    pub fn new(model_dir: &str) -> Result<Self> {
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer.encoder = Some(format!("{}/encoder.int8.onnx", model_dir));
        config.model_config.transducer.decoder = Some(format!("{}/decoder.int8.onnx", model_dir));
        config.model_config.transducer.joiner = Some(format!("{}/joiner.int8.onnx", model_dir));
        config.model_config.tokens = Some(format!("{}/tokens.txt", model_dir));
        config.model_config.num_threads = 4;
        // Transducer equivalent of beam search, and the only decode knob sherpa
        // exposes. Matters most on low-confidence audio like whispering. Cheap
        // here because the cost is in the 650MB encoder, which runs once either
        // way — only the 9MB decoder/joiner re-run per path.
        config.decoding_method = Some("modified_beam_search".into());

        let recognizer = OfflineRecognizer::create(&config)
            .ok_or_else(|| anyhow::anyhow!("Failed to create OfflineRecognizer"))?;
        Ok(Self { recognizer })
    }

    fn decode_chunk(&self, audio: &[f32]) -> Result<String> {
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(SAMPLE_RATE as i32, audio);
        self.recognizer.decode(&stream);
        let result = stream.get_result()
            .ok_or_else(|| anyhow::anyhow!("No result from stream"))?;
        Ok(result.text.clone())
    }
}

impl ASREngine for ParakeetEngine {
    fn transcribe(&mut self, audio: &[f32], _prompt: Option<&str>, _language: Option<&str>) -> Result<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut pos = 0;
        while pos < audio.len() {
            let end = split_point(audio, pos, MAX_CHUNK);
            let text = self.decode_chunk(&audio[pos..end])?;
            if !text.trim().is_empty() {
                parts.push(text.trim().to_string());
            }
            pos = end;
        }
        Ok(parts.join(" "))
    }
}

// Ensure it implements Send (since sherpa-onnx OfflineRecognizer might not by default depending on the bindings, but usually it does)
unsafe impl Send for ParakeetEngine {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::WIN;

    #[test]
    fn chunking_covers_audio_and_cuts_on_silence() {
        // Short audio stays a single chunk.
        let short = vec![0.5f32; SAMPLE_RATE];
        assert_eq!(split_point(&short, 0, MAX_CHUNK), short.len());

        // 100 minutes of tone with a silent gap 1s before the hard cap.
        let mut audio = vec![0.5f32; 100 * 60 * SAMPLE_RATE];
        let gap = MAX_CHUNK - SAMPLE_RATE;
        audio[gap..gap + WIN].fill(0.0);
        let end = split_point(&audio, 0, MAX_CHUNK);
        assert!(end > gap && end <= gap + WIN, "cut {} not in gap", end);

        // Walking the whole buffer terminates and covers every sample.
        let mut pos = 0;
        let mut chunks = 0;
        while pos < audio.len() {
            let next = split_point(&audio, pos, MAX_CHUNK);
            assert!(next > pos && next - pos <= MAX_CHUNK);
            pos = next;
            chunks += 1;
        }
        assert_eq!(pos, audio.len());
        assert!(chunks >= 100);
    }
}
