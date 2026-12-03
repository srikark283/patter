use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

pub(crate) const SAMPLE_RATE: u32 = 16_000;

pub(crate) fn path(data_dir: &Path, id: &str) -> Option<PathBuf> {
    let suffix = id.strip_prefix("recording-")?;
    if suffix.is_empty() || suffix.len() > 39 || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(data_dir.join("meeting-audio").join(format!("{id}.wav")))
}

pub(crate) fn save(destination: &Path, samples: &[f32]) -> io::Result<()> {
    std::fs::create_dir_all(destination.parent().unwrap())?;
    let staging = destination.with_extension("tmp");
    let result = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut wav = BufWriter::new(options.open(&staging)?);
        write_pcm(&mut wav, samples)?;
        wav.flush()?;
        wav.get_ref().sync_all()?;
        drop(wav);
        std::fs::rename(&staging, destination)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(staging);
    }
    result
}

pub(crate) fn write_pcm(mut wav: impl Write, samples: &[f32]) -> io::Result<()> {
    let data_size = u32::try_from(samples.len())
        .ok()
        .and_then(|len| len.checked_mul(2))
        .filter(|len| *len <= u32::MAX - 36)
        .ok_or_else(|| io::Error::other("Recording exceeds the WAV size limit"))?;

    wav.write_all(b"RIFF")?;
    wav.write_all(&(data_size + 36).to_le_bytes())?;
    wav.write_all(b"WAVEfmt ")?;
    wav.write_all(&16u32.to_le_bytes())?; // PCM format block size
    wav.write_all(&1u16.to_le_bytes())?; // PCM
    wav.write_all(&1u16.to_le_bytes())?; // mono
    wav.write_all(&SAMPLE_RATE.to_le_bytes())?;
    wav.write_all(&(SAMPLE_RATE * 2).to_le_bytes())?;
    wav.write_all(&2u16.to_le_bytes())?; // bytes per sample
    wav.write_all(&16u16.to_le_bytes())?;
    wav.write_all(b"data")?;
    wav.write_all(&data_size.to_le_bytes())?;
    for sample in samples {
        wav.write_all(&((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes())?;
    }
    Ok(())
}

pub(crate) fn load(path: &Path) -> anyhow::Result<Vec<f32>> {
    use rodio::Source;
    let reader = rodio::Decoder::new(std::io::BufReader::new(std::fs::File::open(path)?))?;
    anyhow::ensure!(
        reader.channels() == 1 && reader.sample_rate() == SAMPLE_RATE,
        "Unexpected meeting recording format"
    );
    Ok(reader.convert_samples::<f32>().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_paths_cannot_escape_the_audio_directory() {
        let base = Path::new("app-data");
        assert!(path(base, "recording-123")
            .unwrap()
            .starts_with(base.join("meeting-audio")));
        for id in [
            "123",
            "recording-",
            "recording-../settings",
            "recording-12/34",
        ] {
            assert!(path(base, id).is_none());
        }
    }

    #[test]
    fn writes_playable_pcm_wave() {
        let dest = std::env::temp_dir().join(format!("patter-wave-{}.wav", std::process::id()));
        save(&dest, &[0.0, 0.5, -1.0]).unwrap();
        let reader =
            rodio::Decoder::new(std::io::BufReader::new(std::fs::File::open(&dest).unwrap()))
                .unwrap();
        use rodio::Source;
        assert_eq!(reader.sample_rate(), SAMPLE_RATE);
        assert_eq!(reader.channels(), 1);
        assert_eq!(reader.count(), 3);
        let recovered = load(&dest).unwrap();
        assert!((recovered[1] - 0.5).abs() < 0.001);
        assert!((recovered[2] + 1.0).abs() < 0.001);
        std::fs::remove_file(dest).unwrap();
    }
}
