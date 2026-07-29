use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub struct Recording {
    stream: Option<cpal::Stream>,
    samples: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
    pub sample_rate: u32,
    pub channels: u16,
}

impl Recording {
    pub fn start(live_cb: Option<Box<dyn Fn(Vec<f32>) + Send>>) -> anyhow::Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| anyhow::anyhow!("找不到麥克風裝置"))?;

        let config = device.default_input_config()?;
        let sample_rate = config.sample_rate().0;
        let channels = config.channels();

        let samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
        let samples_clone = samples.clone();
        let level = Arc::new(AtomicU32::new(0));
        let level_clone = level.clone();

        let stream = device.build_input_stream(
            &config.into(),
            move |data: &[f32], _| {
                if let Ok(mut s) = samples_clone.lock() {
                    s.extend_from_slice(data);
                }
                if let Some(cb) = &live_cb {
                    cb(data.to_vec());
                }
                let rms = (data.iter().map(|sample| sample * sample).sum::<f32>()
                    / data.len().max(1) as f32)
                    .sqrt()
                    .clamp(0.0, 1.0);
                level_clone.store((rms * 10_000.0) as u32, Ordering::Relaxed);
            },
            |err| eprintln!("音訊錯誤: {}", err),
            None,
        )?;
        stream.play()?;

        Ok(Recording {
            stream: Some(stream),
            samples,
            level,
            sample_rate,
            channels,
        })
    }

    pub fn level(&self) -> f32 {
        self.level.load(Ordering::Relaxed) as f32 / 10_000.0
    }

    /// Returns Ok(None) if the recording is too quiet (silence protection).
    pub fn finish(mut self) -> anyhow::Result<Option<Vec<u8>>> {
        drop(self.stream.take());
        std::thread::sleep(std::time::Duration::from_millis(50));

        let samples = self.samples.lock().unwrap();

        if samples.is_empty() {
            return Ok(None);
        }
        let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        if rms < 0.01 {
            return Ok(None);
        }

        encode_wav(&samples, self.sample_rate, self.channels).map(Some)
    }
}

fn encode_wav(samples: &[f32], sample_rate: u32, channels: u16) -> anyhow::Result<Vec<u8>> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut cursor, spec)?;
    for &sample in samples.iter() {
        let s = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(s)?;
    }
    writer.finalize()?;
    Ok(cursor.into_inner())
}
