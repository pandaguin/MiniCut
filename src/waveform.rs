use crate::{
    media::{tool, JobControl},
    model::Media,
};
use std::{
    fs,
    io::{Read, Write},
    process::{Command, Stdio},
};
pub const BINS_PER_SECOND: f64 = 100.0;
#[derive(Default)]
pub struct Waveform {
    pub peaks: Vec<[f32; 2]>,
}
impl Waveform {
    pub fn span(&self, start: f64, end: f64) -> [f32; 2] {
        let a = (start.max(0.0) * BINS_PER_SECOND).floor() as usize;
        let b = ((end.max(0.0) * BINS_PER_SECOND).ceil() as usize)
            .max(a + 1)
            .min(self.peaks.len());
        self.peaks
            .get(a..b)
            .unwrap_or_default()
            .iter()
            .fold([0.0, 0.0], |p, x| [p[0].min(x[0]), p[1].max(x[1])])
    }
}
pub fn load_or_build(media: &Media, control: &JobControl) -> Result<Waveform, String> {
    if !media.has_audio {
        return Ok(Waveform::default());
    }
    let path = media.proxy.with_file_name("waveform-v1.bin");
    let max_bins = (crate::model::seconds(media.duration) * BINS_PER_SECOND).ceil() as usize + 100;
    if fs::metadata(&path).is_ok_and(|m| m.len() <= (max_bins * 8 + 4) as u64) {
        if let Ok(bytes) = fs::read(&path) {
            if bytes.starts_with(b"MCW1") && (bytes.len() - 4) % 8 == 0 {
                let peaks: Vec<_> = bytes[4..]
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| {
                        [
                            f32::from_le_bytes(b[..4].try_into().unwrap()),
                            f32::from_le_bytes(b[4..].try_into().unwrap()),
                        ]
                    })
                    .collect();
                if !peaks.is_empty()
                    && peaks.iter().all(|p| {
                        p[0].is_finite()
                            && p[1].is_finite()
                            && p[0] >= -1.0
                            && p[1] <= 1.0
                            && p[0] <= p[1]
                    })
                {
                    return Ok(Waveform { peaks });
                }
            }
        }
    }
    let mut child = Command::new(tool("ffmpeg"))
        .args(["-v", "error", "-nostdin", "-threads", "1", "-i"])
        .arg(&media.proxy)
        .args([
            "-vn", "-sn", "-dn", "-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "f32le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("Cannot read waveform audio")?;
    *control.process.0.lock().unwrap() = Some(child);
    if control.is_cancelled() {
        control.process.kill();
    }
    let mut peaks = Vec::new();
    let mut buffer = [0u8; 480 * 4];
    let mut read_error = None;
    loop {
        let mut used = 0;
        while used < buffer.len() {
            match out.read(&mut buffer[used..]) {
                Ok(0) => break,
                Ok(n) => used += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    read_error = Some(e.to_string());
                    break;
                }
            }
        }
        if used == 0 || control.is_cancelled() || read_error.is_some() {
            break;
        }
        let peak = buffer[..used]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b).clamp(-1.0, 1.0))
            .fold([0.0_f32; 2], |p, x| [p[0].min(x), p[1].max(x)]);
        peaks.push(peak);
        if peaks.len() > max_bins {
            read_error = Some("Waveform exceeds clip duration".into());
            break;
        }
        if used < buffer.len() {
            break;
        }
    }
    if read_error.is_some() || control.is_cancelled() {
        control.process.kill();
    }
    let success = control.process.reap();
    if control.is_cancelled() {
        return Err("Cancelled".into());
    }
    if let Some(e) = read_error {
        return Err(e);
    }
    if !success || peaks.is_empty() {
        return Err("Could not read the audio waveform".into());
    }
    let temp = path.with_extension(format!("{}.part", std::process::id()));
    let mut file = std::io::BufWriter::new(fs::File::create(&temp).map_err(|e| e.to_string())?);
    file.write_all(b"MCW1").map_err(|e| e.to_string())?;
    for p in &peaks {
        for v in p {
            file.write_all(&v.to_le_bytes())
                .map_err(|e| e.to_string())?;
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    fs::rename(temp, path).map_err(|e| e.to_string())?;
    Ok(Waveform { peaks })
}
