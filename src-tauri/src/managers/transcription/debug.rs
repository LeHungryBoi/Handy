//! Live-decode debug snapshot for the overlay's `Debug` style: which decoder
//! was chosen and why, the chunking thresholds, and every chunk's state and
//! timing. Emitted as `decode-debug-event` while the overlay style is Debug;
//! silent otherwise so normal sessions pay nothing for it.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::AppHandle;
use tauri_specta::Event;

use crate::audio_toolkit::chunking::{self, Chunker};
use crate::audio_toolkit::vad::SpeechScorer;
use crate::engine_supervisor::LoadedInfo;
use crate::settings::{get_settings, AppSettings, OverlayStyle, VadBackend};

use super::policy::LiveDecode;
use super::StreamPerf;

/// Minimum gap between routine snapshots while audio keeps arriving.
const TICK_INTERVAL: Duration = Duration::from_millis(120);

/// Seconds of speech per waveform bucket on the gated (top) timeline, and the
/// gated samples that is.
pub const BUCKET_SECS: f64 = 0.1;
const BUCKET_SAMPLES: usize = 1600;
/// Width of the raw-input sliding window in seconds.
pub const WINDOW_SECS: f64 = 12.0;

/// The live audio clock: every raw 16 kHz frame the recorder hands to the live
/// stream is counted here on the audio delivery thread, so the raw sample
/// count (and the debug overlay's raw input window) stays real-time even while
/// the decode worker is busy with a chunk. When the debug overlay is on, an
/// own VAD instance also scores each raw frame here for the sliding window,
/// so its VAD on/off colours never lag behind a chunk decode.
pub struct AudioClock {
    inner: Mutex<AudioClockInner>,
}

struct AudioClockInner {
    samples: usize,
    window: Option<WindowVad>,
}

/// Real-time VAD + peaks of the raw input: every scored frame of the recording
/// (so the top, speech-gated timeline can advance in real time while the decode
/// worker is busy with a chunk) and a sliding ring of the last `WINDOW_SECS`
/// seconds for the raw input window.
struct WindowVad {
    scorer: Box<dyn SpeechScorer>,
    frame: usize,
    /// Raw samples of the frame being assembled (the recorder delivers frames
    /// of the scorer's size, but the clock does not rely on that).
    buf: Vec<f32>,
    /// Whole-recording peak amplitude per frame, parallel to `probs`, oldest
    /// first. Frame `i` covers raw samples starting at `offset_samples`.
    peaks: Vec<f32>,
    /// Whole-recording speech probability per frame, oldest first.
    probs: Vec<f32>,
    /// How many of the newest frames the raw sliding window shows.
    window_frames: usize,
    /// Raw sample index the first scored frame starts at: frames delivered
    /// before the VAD attached were counted but not scored.
    offset_samples: usize,
}

impl WindowVad {
    fn new(scorer: Box<dyn SpeechScorer>, offset_samples: usize) -> Self {
        let frame = scorer.frame_samples().max(1);
        let window_frames = ((WINDOW_SECS * 16_000.0) as usize / frame).max(1);
        Self {
            scorer,
            frame,
            buf: Vec::with_capacity(frame),
            peaks: Vec::new(),
            probs: Vec::new(),
            window_frames,
            offset_samples,
        }
    }

    fn push(&mut self, pcm: &[f32]) {
        for &sample in pcm {
            self.buf.push(sample);
            if self.buf.len() < self.frame {
                continue;
            }
            let peak = self.buf.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
            let prob = match self.scorer.score(&self.buf) {
                Ok(scores) => scores.last().copied().unwrap_or(0.0),
                Err(_) => 0.0,
            };
            self.buf.clear();
            self.peaks.push(peak);
            self.probs.push(prob);
        }
    }
}

/// A read-only view of the audio clock's scored frames, taken under its lock.
struct Frames<'a> {
    peaks: &'a [f32],
    probs: &'a [f32],
    frame: usize,
    offset_samples: usize,
    window_frames: usize,
}

impl AudioClock {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(AudioClockInner {
                samples: 0,
                window: None,
            }),
        }
    }

    /// A new recording starts: forget everything counted so far, and reset the
    /// window's VAD so its scores start from the first sample of this take.
    pub fn reset(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.samples = 0;
        inner.window = None;
    }

    /// Attaches the real-time VAD used by the raw input window. Never replaces
    /// one already running, so the window keeps its pre-load history across the
    /// handoff to the live decode session.
    pub fn attach_vad(&self, scorer: Box<dyn SpeechScorer>) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.window.is_none() {
            let offset_samples = inner.samples;
            inner.window = Some(WindowVad::new(scorer, offset_samples));
        }
    }

    /// Counts a raw frame and feeds it to the window's VAD, if attached.
    pub fn push(&self, pcm: &[f32]) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.samples += pcm.len();
        if let Some(window) = inner.window.as_mut() {
            window.push(pcm);
        }
    }

    /// Raw samples counted so far.
    pub fn samples(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).samples
    }

    /// Runs `f` with the total raw samples counted and the whole-recording
    /// frame history, or `None` when the window VAD isn't attached.
    fn with_frames<R>(&self, f: impl FnOnce(usize, Option<Frames<'_>>) -> R) -> R {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let frames = inner.window.as_ref().map(|window| Frames {
            peaks: &window.peaks,
            probs: &window.probs,
            frame: window.frame,
            offset_samples: window.offset_samples,
            window_frames: window.window_frames,
        });
        f(inner.samples, frames)
    }
}

/// One cut chunk of a live long-form decode.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct ChunkDebugInfo {
    /// 1-based chunk number.
    pub index: u32,
    /// Raw audio time (pauses included).
    pub start_secs: f64,
    pub end_secs: f64,
    /// Position on the speech-gated timeline (pauses removed): what the top
    /// track and the chunk list show, so they line up with `recorded_secs`.
    pub gated_start_secs: f64,
    pub gated_end_secs: f64,
    /// "decoding" | "done" | "failed" | "planned" (monitor-only cut preview)
    pub state: String,
    pub elapsed_ms: Option<u32>,
    pub realtime_factor: Option<f64>,
    pub chars: Option<u32>,
    pub error: Option<String>,
    /// Decoded text of this chunk once `done` (converted to the configured
    /// Chinese script; final filler/cleanup still runs on release).
    pub text: Option<String>,
}

/// Counters of a streaming (non-chunked) live decode.
#[derive(Clone, Debug, Serialize, Deserialize, Type)]
pub struct StreamDebugInfo {
    pub feeds: u32,
    pub updates: u32,
    pub streamed_secs: f64,
    pub compute_secs: f64,
    pub realtime_factor: f64,
    pub revision: i32,
    pub buffered_ms: i64,
    pub audio_committed_ms: i64,
}

/// A complete snapshot of one recording's live decode. The overlay replaces
/// its state with each event; `session` changes on every new recording.
#[derive(Clone, Debug, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct DecodeDebugEvent {
    pub session: u32,
    /// "waiting" | "stream" | "chunked" | "none"
    pub mode: String,
    /// Why that decoder was chosen.
    pub reason: String,
    pub model_id: String,
    pub arch: String,
    pub variant: String,
    pub backend: String,
    pub device: String,
    pub supports_streaming: bool,
    pub supports_long_form: bool,
    pub long_form_chunking: bool,
    pub vad_backend: String,
    pub target_secs: f64,
    pub max_chunk_secs: f64,
    pub min_chunk_secs: f64,
    /// Minimum confirmed pause that cuts a live chunk.
    pub pause_secs: f64,
    pub lookahead_secs: f64,
    pub vad_threshold: f64,
    pub vad_neg_threshold: f64,
    pub min_speech_ms: f64,
    pub min_silence_ms: f64,
    pub speech_pad_ms: f64,
    /// Speech recorded so far on the gated (top) timeline: pauses add nothing,
    /// so it only advances while the VAD hears speech.
    pub recorded_secs: f64,
    /// Raw audio received so far, pauses and background noise included.
    pub raw_recorded_secs: f64,
    /// Gated seconds the VAD has scored so far (≈ `recorded_secs`).
    pub scored_secs: f64,
    /// Gated position of the last cut (audio already cut into chunks).
    pub cut_secs: f64,
    /// Gated audio since the last cut (the pending chunk).
    pub pending_secs: f64,
    pub vad_loaded: bool,
    pub vad_failed: bool,
    /// What the VAD makes of the newest scored audio: "speech" | "silence" |
    /// "unknown" (nothing scored yet).
    pub vad_state: String,
    /// Scored audio the VAD classifies as speech.
    pub speech_secs: f64,
    /// Scored audio the VAD classifies as silence.
    pub silence_secs: f64,
    /// Trailing silence right now (0 while speaking).
    pub current_gap_secs: f64,
    /// Most recent completed pause between two speech segments.
    pub last_pause_secs: f64,
    /// Pauses between speech segments detected so far.
    pub pause_count: u32,
    /// Peak amplitude (0..1) of the speech-gated audio per `bucket_secs`
    /// bucket on the top timeline, oldest first: bucket `i` covers
    /// `[i * bucket_secs, (i + 1) * bucket_secs)`. Only speech frames go in,
    /// so background noise and pauses never show here.
    pub waveform: Vec<f32>,
    /// Seconds of speech each `waveform` bucket covers.
    pub bucket_secs: f64,
    /// Raw input sliding window: peak amplitude (0..1) per VAD frame of the
    /// last `window_secs` seconds, oldest first, newest last. Advances in real
    /// time, silence and background noise included.
    pub window_waveform: Vec<f32>,
    /// Speech probability (0..1) of the same raw frames as `window_waveform`
    /// (parallel array), from the audio clock's own VAD.
    pub window_vad: Vec<f32>,
    /// Seconds per `window_waveform` / `window_vad` element (one VAD frame).
    pub window_bucket_secs: f64,
    /// Width of the raw input window in seconds.
    pub window_secs: f64,
    /// Pending seconds at which a chunk is cut even with no pause at all
    /// (`max_chunk_secs`; live cuts at the first confirmed pause before it).
    pub cut_threshold_secs: f64,
    /// Chunks cut so far, in order.
    pub chunks: Vec<ChunkDebugInfo>,
    /// Joined text of all `done` chunks so far, in chunk order with the same
    /// spacing rules as the final transcript. Empty unless live-chunked.
    pub preview_text: String,
    /// Whether chunks decode in parallel. Always false: the single stream
    /// worker decodes one chunk at a time and queues the audio that arrives
    /// meanwhile.
    pub parallel: bool,
    pub stream: Option<StreamDebugInfo>,
    /// "recording" | "finalizing" | "done"
    pub stage: String,
    pub session_elapsed_ms: u32,
}

fn apply_thresholds(event: &mut DecodeDebugEvent, profile: chunking::ChunkProfile) {
    let t = chunking::thresholds(profile);
    event.target_secs = t.target_secs;
    event.max_chunk_secs = t.max_chunk_secs;
    event.min_chunk_secs = t.min_chunk_secs;
    event.pause_secs = t.pause_secs;
    event.lookahead_secs = t.lookahead_secs;
    event.vad_threshold = t.vad_threshold as f64;
    event.vad_neg_threshold = t.vad_neg_threshold as f64;
    event.min_speech_ms = t.min_speech_ms;
    event.min_silence_ms = t.min_silence_ms;
    event.speech_pad_ms = t.speech_pad_ms;
    event.cut_threshold_secs = t.max_chunk_secs;
}

fn blank_event(session: u32, mode: &str, reason: &str) -> DecodeDebugEvent {
    let mut event = DecodeDebugEvent {
        session,
        mode: mode.to_string(),
        reason: reason.to_string(),
        model_id: String::new(),
        arch: String::new(),
        variant: String::new(),
        backend: String::new(),
        device: String::new(),
        supports_streaming: false,
        supports_long_form: false,
        long_form_chunking: false,
        vad_backend: String::new(),
        target_secs: 0.0,
        max_chunk_secs: 0.0,
        min_chunk_secs: 0.0,
        pause_secs: 0.0,
        lookahead_secs: 0.0,
        vad_threshold: 0.0,
        vad_neg_threshold: 0.0,
        min_speech_ms: 0.0,
        min_silence_ms: 0.0,
        speech_pad_ms: 0.0,
        recorded_secs: 0.0,
        raw_recorded_secs: 0.0,
        scored_secs: 0.0,
        cut_secs: 0.0,
        pending_secs: 0.0,
        vad_loaded: false,
        vad_failed: false,
        vad_state: "unknown".to_string(),
        speech_secs: 0.0,
        silence_secs: 0.0,
        current_gap_secs: 0.0,
        last_pause_secs: 0.0,
        pause_count: 0,
        waveform: Vec::new(),
        bucket_secs: 0.0,
        window_waveform: Vec::new(),
        window_vad: Vec::new(),
        window_bucket_secs: 0.0,
        window_secs: WINDOW_SECS,
        cut_threshold_secs: 0.0,
        chunks: Vec::new(),
        preview_text: String::new(),
        parallel: false,
        stream: None,
        stage: "recording".to_string(),
        session_elapsed_ms: 0,
    };
    apply_thresholds(&mut event, chunking::ChunkProfile::LIVE);
    event
}

fn emit(app: &AppHandle, event: &DecodeDebugEvent) {
    let _ = event.emit(app);
}

fn debug_enabled(app: &AppHandle) -> bool {
    get_settings(app).overlay_style == OverlayStyle::Debug
        || get_settings(app).overlay_style == OverlayStyle::DebugMinimal
}

fn on_off(value: bool) -> &'static str {
    if value {
        "ON"
    } else {
        "OFF"
    }
}

/// Emitted when no transcribe-cpp model is loaded, so nothing decodes live.
pub fn emit_no_model(app: &AppHandle, session: u32, model_id: &str) {
    if !debug_enabled(app) {
        return;
    }
    let mut event = blank_event(
        session,
        "none",
        "no transcribe-cpp model loaded → decoded in batch after you stop",
    );
    event.model_id = model_id.to_string();
    event.stage = "done".to_string();
    emit(app, &event);
}

struct Shared {
    enabled: bool,
    event: DecodeDebugEvent,
    started: Instant,
    /// Throttle clocks are per source: the audio-thread ticks, worker ticks
    /// and stream ticks must never starve each other's emissions.
    last_tick_emit: Instant,
    last_audio_emit: Instant,
    last_stream_emit: Instant,
}

/// Cheap cloneable handle used by the stream worker and the streaming
/// callback to publish snapshots to the overlay.
#[derive(Clone)]
pub struct DebugReporter {
    app: AppHandle,
    shared: Arc<Mutex<Shared>>,
    clock: Arc<AudioClock>,
}

impl DebugReporter {
    /// Starts reporting for one live recording session with the decoder
    /// `mode` picked for `info`. `clock` is the live audio clock the recorder
    /// feeds, so `recorded_secs` and the waveform stay real-time even while
    /// the worker is decoding a chunk.
    pub fn new(
        app: &AppHandle,
        session: u32,
        info: &LoadedInfo,
        model_id: &str,
        mode: LiveDecode,
        settings: &AppSettings,
        clock: Arc<AudioClock>,
    ) -> Self {
        let (mode_name, reason) = match mode {
            LiveDecode::Stream => (
                "stream",
                "model advertises streaming → decoded continuously while you speak, no chunking"
                    .to_string(),
            ),
            LiveDecode::Chunked => (
                "chunked",
                format!(
                    "not streaming · long_form_chunking={} · model long_form={} → long audio is cut at pauses and decoded chunk by chunk",
                    on_off(settings.long_form_chunking),
                    on_off(info.supports_long_form),
                ),
            ),
            LiveDecode::None => (
                "none",
                if !settings.long_form_chunking {
                    "not streaming · long_form_chunking=OFF → nothing decodes while you speak; one batch run after you stop"
                        .to_string()
                } else {
                    "model handles long audio itself (long_form=true) → nothing decodes while you speak; one batch run after you stop"
                        .to_string()
                },
            ),
        };
        let mut event = blank_event(session, mode_name, &reason);
        apply_thresholds(
            &mut event,
            settings.live_chunk_profile_for_model(info.supports_long_form),
        );
        event.model_id = model_id.to_string();
        event.arch = info.arch.clone();
        event.variant = info.variant.clone();
        event.backend = info.backend.clone();
        event.device = info.device.clone();
        event.supports_streaming = info.capabilities.supports_streaming;
        event.supports_long_form = info.supports_long_form;
        event.long_form_chunking = settings.long_form_chunking;
        event.vad_backend = match settings.vad_backend {
            VadBackend::Silero => "silero".to_string(),
            VadBackend::Earshot => "earshot".to_string(),
        };
        clock.with_frames(|samples, frames| apply_window(&mut event, frames.as_ref(), samples));
        Self::from_event(app, event, clock)
    }

    /// Reporter for the pre-load wait: `mode` stays `"waiting"` while the
    /// audio thread's `audio_tick` keeps the raw input window live.
    pub fn waiting(app: &AppHandle, session: u32, model_id: &str, clock: Arc<AudioClock>) -> Self {
        let mut event = blank_event(session, "waiting", "waiting for the model / engine…");
        event.model_id = model_id.to_string();
        clock.with_frames(|samples, frames| apply_window(&mut event, frames.as_ref(), samples));
        Self::from_event(app, event, clock)
    }

    fn from_event(app: &AppHandle, event: DecodeDebugEvent, clock: Arc<AudioClock>) -> Self {
        let now = Instant::now();
        Self {
            app: app.clone(),
            shared: Arc::new(Mutex::new(Shared {
                enabled: debug_enabled(app),
                event,
                started: now,
                last_tick_emit: now - TICK_INTERVAL,
                last_audio_emit: now - TICK_INTERVAL,
                last_stream_emit: now - TICK_INTERVAL,
            })),
            clock,
        }
    }

    /// Emits the plan snapshot (mode, reason, thresholds) right away.
    pub fn emit_initial(&self) {
        self.update(|_| true);
    }

    /// Stops this reporter from emitting any more events (e.g. a newer
    /// session took over the overlay). Used on session handoff so an older
    /// worker's late snapshots never overwrite the active session's.
    pub fn stop(&self) {
        let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        shared.enabled = false;
    }

    /// Locks the shared state, mutates it, and emits when `mutate` returns
    /// true. No-op while reporting is off. Does not touch any throttle clock.
    fn update(&self, mutate: impl FnOnce(&mut Shared) -> bool) {
        let mut shared = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if !shared.enabled {
            return;
        }
        if !mutate(&mut shared) {
            return;
        }
        shared.event.session_elapsed_ms =
            shared.started.elapsed().as_millis().min(u32::MAX as u128) as u32;
        let event = shared.event.clone();
        drop(shared);
        emit(&self.app, &event);
    }

    /// Refreshes the chunker counters and the speech-gated top timeline.
    /// Throttled unless `force` is set, so a 15–24 Hz audio feed costs a few
    /// events per second at most.
    pub fn tick(&self, chunker: &Chunker, stage: &str, force: bool) {
        self.update(|shared| {
            if !force && shared.last_tick_emit.elapsed() < TICK_INTERVAL {
                return false;
            }
            shared.last_tick_emit = Instant::now();
            refresh_chunker_view(&mut shared.event, chunker, stage, &self.clock);
            true
        });
    }

    /// Real-time refresh from the audio delivery thread: advances the raw audio
    /// clock, the raw input sliding window, and the speech-gated top timeline
    /// and VAD state from the clock's own VAD, so the overlay keeps up while
    /// the decode worker is busy with a chunk (the chunker only sees queued
    /// audio once the worker drains it). Throttled on its own clock,
    /// independent of [`tick`](Self::tick).
    pub fn audio_tick(&self) {
        self.update(|shared| {
            if shared.last_audio_emit.elapsed() < TICK_INTERVAL {
                return false;
            }
            shared.last_audio_emit = Instant::now();
            refresh_live(&mut shared.event, &self.clock);
            true
        });
    }

    pub fn chunk_started(&self, chunker: &Chunker, index: u32, start_secs: f64, end_secs: f64) {
        self.update(|shared| {
            shared.event.chunks.push(ChunkDebugInfo {
                index,
                start_secs,
                end_secs,
                gated_start_secs: 0.0,
                gated_end_secs: 0.0,
                state: "decoding".to_string(),
                elapsed_ms: None,
                realtime_factor: None,
                chars: None,
                error: None,
                text: None,
            });
            refresh_chunker_view(&mut shared.event, chunker, "recording", &self.clock);
            true
        });
    }

    /// Records a segment cut made by the monitor-only chunker (batch-only
    /// decode mode): shown on the top timeline as a planned cut preview, with
    /// no model decode attached to it.
    pub fn chunk_planned(&self, chunker: &Chunker, index: u32, start_secs: f64, end_secs: f64) {
        self.update(|shared| {
            shared.event.chunks.push(ChunkDebugInfo {
                index,
                start_secs,
                end_secs,
                gated_start_secs: 0.0,
                gated_end_secs: 0.0,
                state: "planned".to_string(),
                elapsed_ms: None,
                realtime_factor: None,
                chars: None,
                error: None,
                text: None,
            });
            refresh_chunker_view(&mut shared.event, chunker, "recording", &self.clock);
            true
        });
    }

    pub fn chunk_done(
        &self,
        chunker: &Chunker,
        index: u32,
        elapsed: Duration,
        audio_secs: f64,
        chars: usize,
        text: &str,
    ) {
        self.update(|shared| {
            let elapsed_secs = elapsed.as_secs_f64().max(1e-6);
            if let Some(chunk) = shared.event.chunks.iter_mut().find(|c| c.index == index) {
                chunk.state = "done".to_string();
                chunk.elapsed_ms = Some(elapsed.as_millis().min(u32::MAX as u128) as u32);
                chunk.realtime_factor = Some(audio_secs / elapsed_secs);
                chunk.chars = Some(chars.min(u32::MAX as usize) as u32);
                chunk.text = Some(text.to_string());
            }
            let texts: Vec<&str> = shared
                .event
                .chunks
                .iter()
                .filter(|c| c.state == "done")
                .filter_map(|c| c.text.as_deref())
                .collect();
            shared.event.preview_text = chunking::join_transcripts(&texts);
            refresh_chunker_view(&mut shared.event, chunker, "recording", &self.clock);
            true
        });
    }

    pub fn chunk_failed(&self, chunker: &Chunker, index: u32, error: &str) {
        self.update(|shared| {
            if let Some(chunk) = shared.event.chunks.iter_mut().find(|c| c.index == index) {
                chunk.state = "failed".to_string();
                chunk.error = Some(error.to_string());
            }
            refresh_chunker_view(&mut shared.event, chunker, "recording", &self.clock);
            true
        });
    }

    /// Refreshes the streaming counters; throttled on its own clock.
    pub fn stream_tick(&self, perf: &StreamPerf, force: bool) {
        self.update(|shared| {
            if !force && shared.last_stream_emit.elapsed() < TICK_INTERVAL {
                return false;
            }
            shared.last_stream_emit = Instant::now();
            shared.event.stream = Some(perf.debug_info());
            if force && shared.event.stage != "finalizing" {
                shared.event.stage = "recording".to_string();
            }
            true
        });
    }

    /// Sets the decode stage ("recording" | "finalizing" | "done") and emits.
    pub fn set_stage(&self, stage: &str) {
        self.update(|shared| {
            shared.event.stage = stage.to_string();
            true
        });
    }
}

/// Refreshes all chunker-derived fields together, so every snapshot (ticks
/// and chunk state changes alike) has consistent counters, waveform and
/// chunk positions on the speech-gated timeline. The timeline and VAD fields
/// come from the audio clock's own VAD, which is always ahead of the chunker
/// while the worker has frames queued behind a decoding chunk.
fn refresh_chunker_view(
    event: &mut DecodeDebugEvent,
    chunker: &Chunker,
    stage: &str,
    clock: &AudioClock,
) {
    let threshold = chunking::thresholds(chunker.profile()).vad_threshold;
    clock.with_frames(|samples, frames| {
        apply_chunker(event, chunker, stage, samples);
        match frames {
            Some(frames) => {
                apply_vad(event, frames.probs, frames.frame, threshold);
                apply_timeline(
                    event,
                    frames.peaks,
                    frames.probs,
                    frames.frame,
                    frames.offset_samples,
                    threshold,
                    Some(chunker.cut_samples()),
                );
                apply_window(event, Some(&frames), samples);
            }
            None => {
                // No live VAD attached (the debug overlay wasn't on when the
                // recording started): fall back to the chunker's own frames.
                apply_vad(event, chunker.probs(), chunker.frame_samples(), threshold);
                apply_timeline(
                    event,
                    chunker.frame_peaks(),
                    chunker.probs(),
                    chunker.frame_samples(),
                    0,
                    threshold,
                    Some(chunker.cut_samples()),
                );
                apply_window(event, None, samples);
            }
        }
    });
}

/// Refreshes what the audio delivery thread can derive on its own while the
/// decode worker is busy with a chunk: raw clock, raw window, and the gated
/// top timeline and VAD state from the clock's VAD. The chunk cut position
/// (`cut_secs`) is already final when it's made, so `pending_secs` grows live
/// until the worker catches up and cuts again.
fn refresh_live(event: &mut DecodeDebugEvent, clock: &AudioClock) {
    let threshold = event.vad_threshold as f32;
    clock.with_frames(|samples, frames| {
        apply_window(event, frames.as_ref(), samples);
        if let Some(frames) = frames {
            apply_vad(event, frames.probs, frames.frame, threshold);
            apply_timeline(
                event,
                frames.peaks,
                frames.probs,
                frames.frame,
                frames.offset_samples,
                threshold,
                None,
            );
        }
    });
}

fn apply_chunker(event: &mut DecodeDebugEvent, chunker: &Chunker, stage: &str, raw_samples: usize) {
    const RATE: f64 = 16_000.0;
    // The audio clock counts every raw frame the recorder delivered, so it
    // stays ahead of the chunker while frames queue behind a decoding chunk.
    event.raw_recorded_secs = raw_samples.max(chunker.samples()) as f64 / RATE;
    event.vad_loaded = chunker.vad_loaded();
    event.vad_failed = chunker.vad_failed();
    event.stage = stage.to_string();
    apply_thresholds(event, chunker.profile());
}

/// Fills the VAD fields from per-frame speech probabilities: speech/silence
/// totals, the trailing silence, and the pauses between speech segments (all
/// raw audio time, relative to `probs`).
fn apply_vad(event: &mut DecodeDebugEvent, probs: &[f32], frame: usize, threshold: f32) {
    const RATE: f64 = 16_000.0;
    if probs.is_empty() || frame == 0 {
        event.vad_state = "unknown".to_string();
        event.speech_secs = 0.0;
        event.silence_secs = 0.0;
        event.current_gap_secs = 0.0;
        event.last_pause_secs = 0.0;
        event.pause_count = 0;
        return;
    }
    let frame_secs = frame as f64 / RATE;
    let speech_frames = probs.iter().filter(|&&p| p >= threshold).count();
    event.speech_secs = speech_frames as f64 * frame_secs;
    event.silence_secs = (probs.len() - speech_frames) as f64 * frame_secs;

    // Trailing silence: how long the user has been quiet right now.
    let gap_frames = probs.iter().rev().take_while(|&&p| p < threshold).count();
    event.current_gap_secs = gap_frames as f64 * frame_secs;
    event.vad_state = if gap_frames == 0 {
        "speech".to_string()
    } else {
        "silence".to_string()
    };

    // Pauses between speech segments, as the chunker's cut planner sees them.
    let segments = chunking::speech_segments(probs, frame, probs.len() * frame);
    let mut pauses: Vec<f64> = segments
        .windows(2)
        .map(|pair| (pair[1].start.saturating_sub(pair[0].end)) as f64 / RATE)
        .filter(|&secs| secs > 0.0)
        .collect();
    event.pause_count = pauses.len() as u32;
    event.last_pause_secs = pauses.pop().unwrap_or(0.0);
}

/// Builds the speech-gated top timeline: `recorded_secs` (speech seconds),
/// the speech-only waveform, and every chunk / cut position mapped from raw
/// audio time onto that gated timeline (pauses take zero space, so the
/// playhead stops while the user is silent). `offset` is the raw sample index
/// the first frame of `probs` covers. `cut_raw` is the chunker's last cut in
/// raw samples, or `None` to keep the cut position already in the event.
fn apply_timeline(
    event: &mut DecodeDebugEvent,
    peaks: &[f32],
    probs: &[f32],
    frame: usize,
    offset: usize,
    threshold: f32,
    cut_raw: Option<usize>,
) {
    const RATE: f64 = 16_000.0;
    event.bucket_secs = BUCKET_SECS;
    if probs.is_empty() || frame == 0 || peaks.len() != probs.len() {
        event.recorded_secs = 0.0;
        event.scored_secs = 0.0;
        event.cut_secs = 0.0;
        event.pending_secs = 0.0;
        event.waveform.clear();
        return;
    }

    // prefix[f] = speech-gated samples in frames [0, f).
    let mut prefix = Vec::with_capacity(probs.len() + 1);
    let mut gated = 0usize;
    prefix.push(0usize);
    for &prob in probs {
        if prob >= threshold {
            gated += frame;
        }
        prefix.push(gated);
    }
    // Raw sample offset -> speech-gated sample offset (pauses collapse).
    let to_gated = |raw: usize| -> usize {
        let rel = raw.saturating_sub(offset);
        let f = (rel / frame).min(probs.len());
        let mut g = prefix[f];
        if f < probs.len() && probs[f] >= threshold {
            g += (rel - f * frame).min(frame);
        }
        g
    };

    // Speech-only waveform on the gated timeline: bucket `i` covers exactly
    // gated samples `[i * BUCKET_SAMPLES, (i + 1) * BUCKET_SAMPLES)`. Indexed
    // by cumulative speech samples (never a rounded frame counter) so bucket
    // positions can never drift away from `recorded_secs` as speech grows.
    let mut waveform: Vec<f32> = Vec::with_capacity(gated / BUCKET_SAMPLES + 1);
    let mut g_pos = 0usize;
    for (i, &prob) in probs.iter().enumerate() {
        if prob < threshold {
            continue;
        }
        let idx = g_pos / BUCKET_SAMPLES;
        g_pos += frame;
        if idx >= waveform.len() {
            waveform.resize(idx + 1, 0.0);
        }
        if peaks[i] > waveform[idx] {
            waveform[idx] = peaks[i];
        }
    }
    // Cover the full speech timeline up to `recorded_secs` (tail bucket too).
    let expected_buckets = gated.div_ceil(BUCKET_SAMPLES);
    waveform.resize(expected_buckets, 0.0);
    event.waveform = waveform;
    event.recorded_secs = gated as f64 / RATE;
    event.scored_secs = gated as f64 / RATE;

    if let Some(raw) = cut_raw {
        event.cut_secs = to_gated(raw) as f64 / RATE;
    }
    event.pending_secs = (event.recorded_secs - event.cut_secs).max(0.0);
    for chunk in &mut event.chunks {
        let start = (chunk.start_secs * RATE).round() as usize;
        let end = (chunk.end_secs * RATE).round() as usize;
        chunk.gated_start_secs = to_gated(start) as f64 / RATE;
        chunk.gated_end_secs = to_gated(end) as f64 / RATE;
    }
}

/// The raw input sliding window: real-time peaks and VAD probabilities of the
/// last `WINDOW_SECS` seconds, from the audio clock (advances even while the
/// worker decodes a chunk, and includes silence and background noise).
fn apply_window(event: &mut DecodeDebugEvent, frames: Option<&Frames>, raw_samples: usize) {
    const RATE: f64 = 16_000.0;
    event.raw_recorded_secs = raw_samples as f64 / RATE;
    event.window_secs = WINDOW_SECS;
    match frames {
        Some(frames) => {
            let start = frames.peaks.len().saturating_sub(frames.window_frames);
            event.window_waveform = frames.peaks[start..].to_vec();
            event.window_vad = frames.probs[start..].to_vec();
            event.window_bucket_secs = frames.frame as f64 / RATE;
        }
        None => {
            event.window_waveform.clear();
            event.window_vad.clear();
            event.window_bucket_secs = 0.0;
        }
    }
}
