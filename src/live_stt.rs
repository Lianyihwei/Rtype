use std::sync::mpsc;
use std::thread;

use block2::RcBlock;
use objc2::rc::autoreleasepool;
use objc2::AnyThread;
use objc2_avf_audio::{AVAudioCommonFormat, AVAudioFormat, AVAudioPCMBuffer};
use objc2_foundation::{NSError, NSLocale, NSString};
use objc2_speech::{
    SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognizer,
    SFSpeechRecognizerAuthorizationStatus,
};
use winit::event_loop::EventLoopProxy;

use crate::UserEvent;

enum SttMsg {
    StartSession(u64),
    Samples(Vec<f32>),
    EndSession,
    Shutdown,
}

/// Persistent live-STT controller. Created once; SFSpeechRecognizer lives for the app lifetime.
pub struct LiveStt {
    tx: mpsc::SyncSender<SttMsg>,
}

/// Cloneable sender for the cpal audio callback.
pub struct LiveSttSender(mpsc::SyncSender<SttMsg>);

impl LiveSttSender {
    pub fn send_samples(&self, samples: Vec<f32>) {
        let _ = self.0.try_send(SttMsg::Samples(samples));
    }
}

impl Drop for LiveStt {
    fn drop(&mut self) {
        let _ = self.tx.send(SttMsg::Shutdown);
    }
}

/// Request speech recognition permission — must be called after NSApplication is ready.
pub fn request_authorization() {
    let block = RcBlock::new(|status: SFSpeechRecognizerAuthorizationStatus| {
        if status != SFSpeechRecognizerAuthorizationStatus::Authorized {
            eprintln!("語音辨識授權未通過 (status={})", status.0);
        }
    });
    unsafe { SFSpeechRecognizer::requestAuthorization(&*block) };
}

impl LiveStt {
    /// Spawn the persistent STT thread. Call after NSApplication/EventLoop is running.
    pub fn start(
        proxy: EventLoopProxy<UserEvent>,
        sample_rate: u32,
        channels: u16,
    ) -> anyhow::Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<SttMsg>(128);

        thread::Builder::new()
            .name("live-stt".into())
            .spawn(move || {
                autoreleasepool(|_pool| {
                    if let Err(e) = stt_thread(proxy, sample_rate, channels, rx) {
                        eprintln!("STT 執行緒錯誤: {e}");
                    }
                });
            })?;

        Ok(LiveStt { tx })
    }

    pub fn sender(&self) -> LiveSttSender {
        LiveSttSender(self.tx.clone())
    }

    /// Call when the user presses the hotkey — prepares a fresh recognition request.
    pub fn start_session(&self, session_id: u64) {
        let _ = self.tx.send(SttMsg::StartSession(session_id));
    }

    /// Call when the user releases the hotkey.
    pub fn end_session(&self) {
        let _ = self.tx.send(SttMsg::EndSession);
    }
}

fn stt_thread(
    proxy: EventLoopProxy<UserEvent>,
    sample_rate: u32,
    channels: u16,
    rx: mpsc::Receiver<SttMsg>,
) -> anyhow::Result<()> {
    unsafe {
        // Create recognizer ONCE — Apple recommends reusing it across sessions
        let locale_id = NSString::from_str("zh-TW");
        let locale = NSLocale::localeWithLocaleIdentifier(&locale_id);
        let recognizer = SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale)
            .ok_or_else(|| anyhow::anyhow!("SFSpeechRecognizer 無法初始化"))?;

        if !recognizer.isAvailable() {
            return Err(anyhow::anyhow!("SFSpeechRecognizer 目前不可用"));
        }

        let audio_format = AVAudioFormat::initWithCommonFormat_sampleRate_channels_interleaved(
            AVAudioFormat::alloc(),
            AVAudioCommonFormat::PCMFormatFloat32,
            sample_rate as f64,
            channels as u32,
            true,
        )
        .ok_or_else(|| anyhow::anyhow!("無法建立 AVAudioFormat"))?;

        // Session loop — recognizer is reused, request/task created fresh each session
        'outer: loop {
            // Wait for StartSession (drain any stray messages between sessions)
            let session_id = loop {
                match rx.recv() {
                    Ok(SttMsg::StartSession(session_id)) => break session_id,
                    Ok(SttMsg::Shutdown) | Err(_) => break 'outer,
                    _ => {} // ignore stale Samples / EndSession
                }
            };

            // Fresh request + task for this session
            let request = SFSpeechAudioBufferRecognitionRequest::init(
                SFSpeechAudioBufferRecognitionRequest::alloc(),
            );
            request.setShouldReportPartialResults(true);

            let proxy_clone = proxy.clone();
            let block = RcBlock::new(
                move |result: *mut SFSpeechRecognitionResult, _error: *mut NSError| {
                    if result.is_null() {
                        return;
                    }
                    let transcription = (*result).bestTranscription();
                    let text = transcription.formattedString().to_string();
                    if !text.is_empty() {
                        let _ = proxy_clone.send_event(UserEvent::LiveText(session_id, text));
                    }
                },
            );

            // Keep task retained to prevent early cancellation
            let _task = recognizer.recognitionTaskWithRequest_resultHandler(&*request, &*block);

            // Feed audio until EndSession or Shutdown
            loop {
                match rx.recv() {
                    Ok(SttMsg::Samples(samples)) => {
                        feed_samples(&audio_format, &request, &samples, channels);
                    }
                    Ok(SttMsg::EndSession) | Ok(SttMsg::StartSession(_)) => {
                        request.endAudio();
                        break;
                    }
                    Ok(SttMsg::Shutdown) | Err(_) => {
                        request.endAudio();
                        break 'outer;
                    }
                }
            }
        }
    }
    Ok(())
}

unsafe fn feed_samples(
    audio_format: &AVAudioFormat,
    request: &SFSpeechAudioBufferRecognitionRequest,
    samples: &[f32],
    channels: u16,
) {
    let frame_count = (samples.len() as u32).saturating_div(channels as u32);
    if frame_count == 0 {
        return;
    }
    let Some(buffer) = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
        AVAudioPCMBuffer::alloc(),
        audio_format,
        frame_count,
    ) else {
        return;
    };
    buffer.setFrameLength(frame_count);
    let channel_ptr = buffer.floatChannelData();
    if !channel_ptr.is_null() {
        // Guard against format mismatch: copy at most what the buffer can hold
        let cap = (buffer.frameCapacity() as usize) * (channels as usize);
        let n = samples.len().min(cap);
        std::ptr::copy_nonoverlapping(samples.as_ptr(), (*channel_ptr).as_ptr(), n);
    }
    request.appendAudioPCMBuffer(&buffer);
}
