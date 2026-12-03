pub(crate) mod compatible;
pub mod parakeet;
pub mod whisper;

pub trait ASREngine: Send + Sync {
    fn transcribe(
        &mut self,
        audio: &[f32],
        prompt: Option<&str>,
        language: Option<&str>,
    ) -> anyhow::Result<String>;

    /// Tells the engine the next audio is whispered, so it can decode with
    /// settings suited to low-confidence, unvoiced speech. Engines with no
    /// such knobs ignore it.
    fn set_whisper_mode(&mut self, _on: bool) {}
}

const SAMPLE_RATE: usize = crate::meeting_audio::SAMPLE_RATE as usize;
/// Window scanned at the end of a chunk for a quiet spot to cut on.
const SEARCH: usize = 2 * SAMPLE_RATE;
/// Granularity of the quiet-spot search (100ms).
const WIN: usize = SAMPLE_RATE / 10;

/// End index for the chunk starting at `start`: the hard cap, pulled back to
/// the quietest 100ms in the preceding 2s so the cut lands between words.
/// ponytail: energy-minimum split, no overlap/dedup. Swap for VAD-driven
/// segment boundaries if seams show up mid-word.
fn split_point(audio: &[f32], start: usize, max_chunk: usize) -> usize {
    let hard = start.saturating_add(max_chunk);
    if hard >= audio.len() {
        return audio.len();
    }
    let energy = |at: usize| audio[at..at + WIN].iter().map(|s| s * s).sum::<f32>();
    (hard.saturating_sub(SEARCH).max(start)..hard.saturating_sub(WIN))
        .step_by(WIN / 2)
        .min_by(|&a, &b| energy(a).total_cmp(&energy(b)))
        .map(|quiet| quiet + WIN / 2)
        .unwrap_or(hard)
}
