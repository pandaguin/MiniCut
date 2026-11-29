use crate::{
    dynamics::Meter,
    media::ProcessSlot,
    model::{seconds, Project, Tick},
    render::Plan,
};
use rodio::{OutputStream, OutputStreamHandle, Sink, Source};
use std::{
    io::Read,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

pub struct VideoFrame {
    pub index: Tick,
    pub rgb: Vec<u8>,
}

/// Interleaved stereo samples per timeline tick (48 kHz / 30 fps × 2 channels).
const SAMPLES_PER_TICK: u64 = 3200;

/// One span's audio. It ends exactly after the span's last sample, so the next span,
/// queued behind it on the same sink, starts on the following sample with no gap.
/// Processed sound, the same sound without dynamics (for Bypass), and its meter reading.
pub struct Block {
    pub wet: Vec<f32>,
    pub dry: Vec<f32>,
    pub meter: Meter,
}

struct StreamAudio {
    receiver: Receiver<Block>,
    block: Block,
    cursor: usize,
    cancelled: Arc<AtomicBool>,
    underrun: Arc<AtomicBool>,
    /// Samples handed to the output; the span's clock.
    played: Arc<AtomicU64>,
    limit: u64,
    ended: Arc<AtomicBool>,
    received: bool,
    bypass: Arc<AtomicBool>,
    meter: Arc<Mutex<(Meter, Instant)>>,
}
impl StreamAudio {
    fn end(&self) -> Option<f32> {
        self.ended.store(true, Ordering::Release);
        None
    }
}
impl Iterator for StreamAudio {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.cancelled.load(Ordering::Relaxed) {
            return self.end();
        }
        let played = self.played.load(Ordering::Relaxed);
        if played >= self.limit {
            return self.end();
        }
        if self.cursor >= self.block.wet.len() {
            match self.receiver.try_recv() {
                Ok(block) => {
                    // Published as the block starts playing, so meters follow what is heard.
                    *self.meter.lock().unwrap() = (block.meter, Instant::now());
                    self.block = block;
                    self.cursor = 0;
                    self.received = true;
                }
                Err(TryRecvError::Disconnected) => return self.end(),
                Err(TryRecvError::Empty) => {
                    // Startup latency of a span is waited out; a stall mid-span is reported.
                    if self.received {
                        self.underrun.store(true, Ordering::Relaxed);
                    }
                    return Some(0.0);
                }
            }
            if self.block.wet.is_empty() {
                return Some(0.0);
            }
        }
        let sample = if self.bypass.load(Ordering::Relaxed)
            && self.block.dry.len() == self.block.wet.len()
        {
            self.block.dry[self.cursor]
        } else {
            self.block.wet[self.cursor]
        };
        self.cursor += 1;
        self.played.store(played + 1, Ordering::Relaxed);
        Some(sample)
    }
}
impl Source for StreamAudio {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        48000
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

fn send_bounded<T>(sender: &SyncSender<T>, mut item: T, cancelled: &AtomicBool) -> bool {
    loop {
        if cancelled.load(Ordering::Acquire) {
            return false;
        }
        match sender.try_send(item) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(returned)) => {
                item = returned;
                thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

pub struct Playback {
    // Retain the output device for the lifetime of all sinks.
    _output: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    pub audio_error: Option<String>,
    active: Option<Active>,
    next: Option<Active>,
    /// One sink per play run. Spans are queued on it back to back.
    sink: Option<Sink>,
    /// Hear the sound without compressor, normalize and limiter (preview only, instant).
    pub bypass: Arc<AtomicBool>,
    meter: Arc<Mutex<(Meter, Instant)>>,
}
struct Active {
    cancel: Arc<AtomicBool>,
    video_process: Vec<ProcessSlot>,
    audio_process: ProcessSlot,
    frames: Receiver<VideoFrame>,
    errors: Receiver<String>,
    pending: Option<VideoFrame>,
    audio: Option<(Arc<AtomicU64>, Arc<AtomicBool>)>,
    audio_ready: Arc<AtomicBool>,
    underrun: Arc<AtomicBool>,
    first_frame: bool,
    started: Option<Instant>,
    pub playing: bool,
    pub timeline_start: Tick,
    pub remaining: Tick,
    width: usize,
    height: usize,
}
impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        for slot in &self.video_process {
            slot.kill();
        }
        self.audio_process.kill();
    }
}
impl Active {
    /// Audio is the clock when available, preventing long-take A/V drift.
    fn elapsed(&self) -> Duration {
        match (&self.audio, self.started) {
            (Some((played, _)), _) => Duration::from_secs_f64(
                played.load(Ordering::Relaxed) as f64 / SAMPLES_PER_TICK as f64 / 30.0,
            ),
            (None, Some(started)) => started.elapsed(),
            (None, None) => Duration::ZERO,
        }
    }
}
pub struct PlaybackUpdate {
    pub frame: Option<(Vec<u8>, [usize; 2])>,
    pub time: Tick,
    pub finished: bool,
    pub error: Option<String>,
}
impl Default for Playback {
    fn default() -> Self {
        Self::new()
    }
}
impl Playback {
    pub fn new() -> Self {
        match OutputStream::try_default() {
            Ok((output, handle)) => Self {
                _output: Some(output),
                handle: Some(handle),
                audio_error: None,
                active: None,
                next: None,
                sink: None,
                bypass: Default::default(),
                meter: Arc::new(Mutex::new((Meter::default(), Instant::now()))),
            },
            Err(e) => Self {
                _output: None,
                handle: None,
                audio_error: Some(format!("Audio output unavailable: {e}")),
                active: None,
                next: None,
                sink: None,
                bypass: Default::default(),
                meter: Arc::new(Mutex::new((Meter::default(), Instant::now()))),
            },
        }
    }
    /// The meter reading of the sound being heard; silence once playback has paused.
    pub fn meter(&self) -> Meter {
        let (meter, at) = *self.meter.lock().unwrap();
        if at.elapsed() > Duration::from_millis(250) {
            Meter::default()
        } else {
            meter
        }
    }
    pub fn stop(&mut self) {
        self.active = None;
        self.next = None;
        self.sink = None;
    }
    pub fn needs_poll(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.playing || !a.first_frame)
    }
    pub fn start(&mut self, project: &Project, time: Tick, playing: bool) -> Result<Tick, String> {
        self.active = None;
        let prepared = self
            .next
            .take()
            .filter(|a| playing && a.timeline_start == time);
        let active = if let Some(mut active) = prepared {
            // Its audio is already queued on the running sink and may have begun.
            active.started.get_or_insert_with(Instant::now);
            active
        } else {
            self.sink = None;
            if playing {
                if let Some(handle) = &self.handle {
                    let sink = Sink::try_new(handle).map_err(|e| e.to_string())?;
                    sink.pause();
                    self.sink = Some(sink);
                }
            }
            let plan = Plan::at(project, time).ok_or("No video at this position.")?;
            self.prepare(plan, playing)?
        };
        let end = active.timeline_start + active.remaining;
        self.active = Some(active);
        Ok(end)
    }
    /// Only prefetch one span, close to its boundary. Its sink stays paused.
    pub fn preload(&mut self, project: &Project) {
        if self.next.is_some() {
            return;
        }
        let Some(active) = &self.active else {
            return;
        };
        if active.started.is_none() || !active.playing {
            return;
        }
        let left = seconds(active.remaining) - active.elapsed().as_secs_f64();
        if left > 1.0 {
            return;
        }
        let end = active.timeline_start + active.remaining;
        if let Some(plan) = Plan::at(project, end) {
            self.next = self.prepare(plan, true).ok();
        }
    }
    fn prepare(&self, plan: Plan, playing: bool) -> Result<Active, String> {
        plan.validate()?;
        let remaining = plan.remaining();
        let cancel = Arc::new(AtomicBool::new(false));
        let (frame_tx, frame_rx) = mpsc::sync_channel(3);
        let (error_tx, error_rx) = mpsc::channel();
        let video_process: Vec<_> = plan.inputs.iter().map(|_| ProcessSlot::default()).collect();
        let audio_process = ProcessSlot::default();
        // Every span carries audio (silence when the clips have none) so the queue and
        // its sample clock run continuously across spans.
        let sink = self.sink.as_ref().filter(|_| playing);
        let audio_ready = Arc::new(AtomicBool::new(sink.is_none()));
        let mut audio = None;
        let underrun = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        let slots = video_process.clone();
        let errors = error_tx.clone();
        let video_plan = plan.clone();
        thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let frames = if playing { remaining } else { 1 };
                let commands = video_plan.video_commands(frames)?;
                let mut readers = Vec::new();
                for (mut command, slot) in commands.into_iter().zip(&slots) {
                    if cancelled.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    let mut child = command
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                        .map_err(|e| e.to_string())?;
                    let out = child.stdout.take().ok_or("Cannot open decoder output.")?;
                    *slot.0.lock().unwrap() = Some(child);
                    if cancelled.load(Ordering::Acquire) {
                        slot.kill();
                        return Ok(());
                    }
                    readers.push(out);
                }
                let size = video_plan.width * video_plan.height * 3;
                let mut second = vec![0; if readers.len() == 2 { size } else { 0 }];
                for index in 0..frames {
                    let mut rgb = vec![0; size];
                    readers[0]
                        .read_exact(&mut rgb)
                        .map_err(|_| "Video decoding ended early. Rebuild the proxy.")?;
                    if readers.len() == 2 {
                        readers[1]
                            .read_exact(&mut second)
                            .map_err(|_| "Transition decoding ended early. Rebuild the proxy.")?;
                    }
                    video_plan.compose(
                        index,
                        &mut rgb,
                        if readers.len() == 2 {
                            Some(&second)
                        } else {
                            None
                        },
                    );
                    if !send_bounded(&frame_tx, VideoFrame { index, rgb }, &cancelled) {
                        break;
                    }
                }
                Ok(())
            })();
            // Always release both decoders, including partial startup or read failure.
            for slot in &slots {
                slot.kill();
                slot.reap();
            }
            if let Err(e) = result {
                if !cancelled.load(Ordering::Acquire) {
                    let _ = errors.send(e);
                }
            }
        });
        if let Some(sink) = sink {
            let (audio_tx, audio_rx) = mpsc::sync_channel(12);
            let cancelled = cancel.clone();
            let slot = audio_process.clone();
            let ready = audio_ready.clone();
            let audio_plan = plan.clone();
            thread::spawn(move || {
                let result = (|| -> Result<(), String> {
                    let mut child = audio_plan
                        .audio_command()
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                        .map_err(|e| e.to_string())?;
                    let mut out = child
                        .stdout
                        .take()
                        .ok_or("Cannot open audio decoder output.")?;
                    *slot.0.lock().unwrap() = Some(child);
                    if cancelled.load(Ordering::Acquire) {
                        slot.kill();
                        return Ok(());
                    }
                    let mut mixer = audio_plan.mixer();
                    let frame = mixer.channels() * 4;
                    let mut chunks = 0;
                    let mut abandoned = false;
                    let mut carry = Vec::new();
                    let mut bytes = vec![0u8; 8192];
                    loop {
                        let read = match out.read(&mut bytes) {
                            Ok(0) | Err(_) => 0,
                            Ok(n) => n,
                        };
                        carry.extend_from_slice(&bytes[..read]);
                        // About 20 ms per block, or what is left at the end.
                        if read > 0 && carry.len() < 1024 * frame {
                            continue;
                        }
                        let whole = carry.len() - carry.len() % frame;
                        let input: Vec<f32> = carry[..whole]
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_le_bytes(*b))
                            .collect();
                        carry.drain(..whole);
                        let (mut wet, mut dry) = (Vec::new(), Vec::new());
                        mixer.process(&input, &mut wet, Some(&mut dry));
                        let block = Block {
                            wet,
                            dry,
                            meter: mixer.take_meter(),
                        };
                        if !block.wet.is_empty() && !send_bounded(&audio_tx, block, &cancelled) {
                            // The span's source ended on its last sample; the decoder's
                            // remainder is not needed.
                            abandoned = true;
                            break;
                        }
                        chunks += 1;
                        if chunks >= 6 {
                            ready.store(true, Ordering::Release);
                        }
                        if read == 0 {
                            break;
                        }
                        if mixer.done() {
                            abandoned = true;
                            break;
                        }
                    }
                    let abandoned = abandoned || cancelled.load(Ordering::Acquire);
                    if abandoned {
                        slot.kill();
                    }
                    if !slot.reap() && !abandoned {
                        return Err("Audio decoding failed.".into());
                    }
                    Ok(())
                })();
                if let Err(e) = result {
                    if !cancelled.load(Ordering::Acquire) {
                        let _ = error_tx.send(e);
                    }
                }
                ready.store(true, Ordering::Release);
            });
            let played = Arc::new(AtomicU64::new(0));
            let ended = Arc::new(AtomicBool::new(false));
            sink.append(StreamAudio {
                receiver: audio_rx,
                block: Block {
                    wet: vec![],
                    dry: vec![],
                    meter: Meter::default(),
                },
                cursor: 0,
                cancelled: cancel.clone(),
                underrun: underrun.clone(),
                played: played.clone(),
                limit: remaining.max(0) as u64 * SAMPLES_PER_TICK,
                ended: ended.clone(),
                received: false,
                bypass: self.bypass.clone(),
                meter: self.meter.clone(),
            });
            audio = Some((played, ended));
        }
        Ok(Active {
            cancel,
            video_process,
            audio_process,
            frames: frame_rx,
            errors: error_rx,
            pending: None,
            audio,
            audio_ready,
            underrun,
            first_frame: false,
            started: None,
            playing,
            timeline_start: plan.start,
            remaining,
            width: plan.width,
            height: plan.height,
        })
    }
    pub fn update(&mut self) -> Option<PlaybackUpdate> {
        let active = self.active.as_mut()?;
        let mut error = active.errors.try_recv().ok();
        let relative = match &active.audio {
            Some((played, _)) => (played.load(Ordering::Relaxed) / SAMPLES_PER_TICK) as Tick,
            None => (active.elapsed().as_secs_f64() * 30.0).floor() as Tick,
        };
        let mut frame = None;
        loop {
            if active.pending.is_none() {
                active.pending = active.frames.try_recv().ok();
            }
            let Some(pending) = &active.pending else {
                break;
            };
            if pending.index > relative && active.first_frame {
                break;
            }
            let pending = active.pending.take().unwrap();
            frame = Some((pending.rgb, [active.width, active.height]));
            active.first_frame = true;
        }
        if active.playing
            && active.first_frame
            && active.started.is_none()
            && active.audio_ready.load(Ordering::Acquire)
        {
            active.started = Some(Instant::now());
            if let Some(sink) = &self.sink {
                sink.play();
            }
        }
        if active.underrun.swap(false, Ordering::Relaxed) {
            error = Some(
                "Playback paused because audio could not keep up. Press Space to resume.".into(),
            );
        }
        // The span ends with its audio; without audio, a rounded-up video duration can
        // outlast the wall clock by one frame.
        let finished = active.playing
            && (relative >= active.remaining
                || match &active.audio {
                    Some((_, ended)) => ended.load(Ordering::Acquire),
                    None => active.started.is_some_and(|t| {
                        t.elapsed().as_secs_f64() >= seconds(active.remaining) + 0.1
                    }),
                });
        Some(PlaybackUpdate {
            frame,
            time: active.timeline_start + relative.min(active.remaining),
            finished,
            error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(
        blocks: Vec<Vec<f32>>,
        ticks: u64,
    ) -> (StreamAudio, Arc<AtomicBool>, SyncSender<Block>) {
        let (tx, rx) = mpsc::sync_channel(16);
        for block in blocks {
            tx.send(wet(block)).unwrap();
        }
        let underrun = Arc::new(AtomicBool::new(false));
        let audio = StreamAudio {
            receiver: rx,
            block: wet(vec![]),
            cursor: 0,
            cancelled: Arc::new(AtomicBool::new(false)),
            underrun: underrun.clone(),
            played: Arc::new(AtomicU64::new(0)),
            limit: ticks * SAMPLES_PER_TICK,
            ended: Arc::new(AtomicBool::new(false)),
            received: false,
            bypass: Default::default(),
            meter: Arc::new(Mutex::new((Meter::default(), Instant::now()))),
        };
        (audio, underrun, tx)
    }
    fn wet(samples: Vec<f32>) -> Block {
        Block {
            dry: vec![0.0; samples.len()],
            wet: samples,
            meter: Meter::default(),
        }
    }

    #[test]
    fn span_audio_ends_on_its_last_sample_even_while_the_decoder_lingers() {
        // The decoder sent more than the span needs and has not exited yet.
        let (audio, underrun, _keep_open) = stream(vec![vec![0.5; 4000], vec![0.5; 4000]], 2);
        let ended = audio.ended.clone();
        let played = audio.played.clone();
        assert_eq!(audio.count(), 6400);
        assert!(ended.load(Ordering::Acquire));
        assert_eq!(played.load(Ordering::Relaxed), 6400);
        assert!(!underrun.load(Ordering::Relaxed));
    }

    #[test]
    fn startup_wait_is_silent_and_not_an_underrun_but_a_mid_span_stall_is() {
        let (mut audio, underrun, tx) = stream(vec![], 1);
        assert_eq!(audio.next(), Some(0.0));
        assert!(!underrun.load(Ordering::Relaxed));
        assert_eq!(audio.played.load(Ordering::Relaxed), 0);
        tx.send(wet(vec![1.0; 2])).unwrap();
        assert_eq!(audio.next(), Some(1.0));
        assert_eq!(audio.next(), Some(1.0));
        assert_eq!(audio.next(), Some(0.0));
        assert!(underrun.load(Ordering::Relaxed));
    }

    #[test]
    fn a_waiting_reap_never_blocks_kill() {
        let slot = ProcessSlot::default();
        let child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        *slot.0.lock().unwrap() = Some(child);
        let waiter = slot.clone();
        let reaped = thread::spawn(move || waiter.reap());
        thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        slot.kill();
        assert!(!reaped.join().unwrap());
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
