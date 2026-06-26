use std::io::Write;
use std::process::Command;

pub enum PreparedAudio {
    Voice(Vec<u8>),
    Audio(Vec<u8>),
}

pub fn prepare(ffmpeg_path: &str, wav: &[u8]) -> PreparedAudio {
    match transcode_to_opus(ffmpeg_path, wav) {
        Ok(ogg) => PreparedAudio::Voice(ogg),
        Err(e) => {
            tracing::warn!(error = %e, "ffmpeg transcode failed; falling back to WAV");
            PreparedAudio::Audio(wav.to_vec())
        }
    }
}

pub fn transcode_to_opus(ffmpeg_path: &str, wav: &[u8]) -> anyhow::Result<Vec<u8>> {
    let dir = tempfile::tempdir()?;
    let in_path = dir.path().join("in.wav");
    let out_path = dir.path().join("out.ogg");
    {
        let mut f = std::fs::File::create(&in_path)?;
        f.write_all(wav)?;
    }
    let status = Command::new(ffmpeg_path)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&in_path)
        .args(["-c:a", "libopus", "-f", "ogg"])
        .arg(&out_path)
        .status()?;
    if !status.success() {
        anyhow::bail!("ffmpeg exited with status {status}");
    }
    Ok(std::fs::read(&out_path)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ffmpeg_falls_back_to_audio() {
        let wav = b"RIFF....WAVE";
        match prepare("definitely-not-a-real-ffmpeg-binary", wav) {
            PreparedAudio::Audio(bytes) => assert_eq!(bytes, wav),
            PreparedAudio::Voice(_) => panic!("expected fallback to WAV"),
        }
    }
}
