//! Long-form chunking: long audio is decoded in chunks cut at pauses, because
//! most models' accuracy degrades past 30-40 s of audio in one run.
//!
//! Cuts come from per-frame voice activity probabilities. Every duration here
//! is in samples of 16 kHz audio, never in frames, so any detector's frame size
//! works with the same rules. The thresholds are Silero's.
//!
//! Ported from pi-voice's `chunking.ts`. The cut plan is the same; the Rust
//! version returns chunks for the caller to decode rather than decoding them.

use std::ops::Range;

use anyhow::Result;
use log::{debug, warn};
use once_cell::sync::Lazy;
use regex::Regex;

use super::constants;
use super::vad::SpeechScorer;

const RATE: usize = constants::WHISPER_SAMPLE_RATE as usize;

/// Where chunks are cut: the cut planner's durations, in samples of 16 kHz
/// audio. The algorithm is shared; live and batch only differ in these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkProfile {
    /// Preferred chunk length: pauses near it score best.
    pub target: usize,
    /// Live upper limit: a hard cap unless `soft_max` is set, in which case it
    /// is a soft cap and cutting past it waits for a natural pause. Also the
    /// hard fallback length when `soft_max` is false.
    pub max_chunk: usize,
    /// Soft-cap ceiling in samples (used only when `soft_max` is true): past
    /// `max_chunk` a live chunk waits for a natural pause until this length,
    /// where the hard-cut fallback still bounds chunk size. Always at least
    /// `max_chunk` via [`ChunkProfile::hard_ceiling`].
    pub hard_max_chunk: usize,
    /// When true, `max_chunk` is a soft cap (cut at the next natural pause
    /// once past it) and `hard_ceiling()` is the hard fallback length.
    pub soft_max: bool,
    /// No chunk is cut shorter than this (unless the audio runs out).
    pub min_chunk: usize,
    /// Minimum confirmed pause that cuts a live chunk, in samples. Ignored by
    /// the batch planner, which scores pauses instead.
    pub pause: usize,
    /// How far before `max_chunk` an eager hard cut may move to land on a
    /// pause or a quiet frame instead of cutting mid-word, in samples.
    /// `0` cuts at exactly `max_chunk`. Live only.
    pub hard_cut_lookback: usize,
    /// Cut at the first confirmed pause of `pause` once the chunk is at least
    /// `min_chunk`, or at `max_chunk` when no such pause comes, scoring every
    /// frame as it arrives, instead of planning cuts over a whole window. Live
    /// only: a cut must not wait for audio that has not been spoken yet.
    pub eager: bool,
}

impl ChunkProfile {
    /// Batch: long chunks, the most context per run for a whole clip decoded
    /// in one go.
    pub const BATCH: Self = Self {
        target: 30 * RATE,
        max_chunk: 40 * RATE,
        hard_max_chunk: 40 * RATE,
        soft_max: false,
        min_chunk: 5 * RATE,
        pause: 0,
        hard_cut_lookback: 0,
        eager: false,
    };
    /// Live (hard-cap base): cut at the first long pause (1.0 s) once the chunk
    /// is at least `min_chunk` (2.5 s), otherwise cut near `max_chunk` (25 s),
    /// snapping up to `hard_cut_lookback` (3 s) back to a short pause or quiet
    /// frame. Native long-form models switch to a soft `max_chunk` via
    /// [`ChunkProfile::with_soft_max`] so their upper limit never chops a
    /// phrase that has not paused.
    pub const LIVE: Self = Self {
        target: 12 * RATE,
        max_chunk: 25 * RATE,
        hard_max_chunk: 25 * RATE,
        soft_max: false,
        min_chunk: RATE * 5 / 2,
        pause: EAGER_PAUSE_SAMPLES,
        hard_cut_lookback: EAGER_HARD_CUT_LOOKBACK_SAMPLES,
        eager: true,
    };

    /// A live (eager) profile from user-facing seconds.
    pub fn from_secs(target: f64, max_chunk: f64, min_chunk: f64) -> Self {
        let to_samples = |secs: f64| (secs * RATE as f64).round() as usize;
        let max_chunk = to_samples(max_chunk);
        Self {
            target: to_samples(target),
            max_chunk,
            hard_max_chunk: max_chunk,
            soft_max: false,
            min_chunk: to_samples(min_chunk),
            pause: EAGER_PAUSE_SAMPLES,
            hard_cut_lookback: EAGER_HARD_CUT_LOOKBACK_SAMPLES,
            eager: true,
        }
    }

    /// The same profile with a different minimum pause before a live cut.
    pub fn with_pause(mut self, pause_secs: f64) -> Self {
        self.pause = (pause_secs.max(0.05) * RATE as f64).round() as usize;
        self
    }

    /// Makes `max_chunk` a soft cap for live cuts: once past it, the chunk
    /// waits for the next natural pause (`SOFT_CAP_PAUSE_SAMPLES`) rather than
    /// cutting mid-phrase, and only falls back to a hard cut at
    /// `hard_max_secs` (never below `max_chunk`).
    pub fn with_soft_max(mut self, hard_max_secs: f64) -> Self {
        self.soft_max = true;
        self.hard_max_chunk = (hard_max_secs.max(0.0) * RATE as f64).round() as usize;
        self
    }

    /// The hard length ceiling for this profile (`hard_max_chunk` when
    /// `soft_max`, `max_chunk` otherwise), never below `max_chunk`.
    pub fn hard_ceiling(&self) -> usize {
        if self.soft_max {
            self.hard_max_chunk.max(self.max_chunk)
        } else {
            self.max_chunk
        }
    }

    /// The same profile with a different hard-cut lookback window (0 disables
    /// lookback and hard-cuts at exactly the ceiling).
    pub fn with_hard_cut_lookback(mut self, secs: f64) -> Self {
        self.hard_cut_lookback = (secs.max(0.0) * RATE as f64).round() as usize;
        self
    }
}

// Silero's `get_speech_timestamps` defaults, as `VadSession::run` applies them.
const THRESHOLD: f32 = 0.5;
const NEG_THRESHOLD: f32 = THRESHOLD - 0.15;
const MIN_SPEECH_SAMPLES: usize = 250 * RATE / 1000;
const MIN_SILENCE_SAMPLES: usize = 100 * RATE / 1000;
const SPEECH_PAD_SAMPLES: usize = 30 * RATE / 1000;
/// Live eager cuts: a pause at least this long cuts a chunk, before it
/// reaches the profile's `max_chunk`. A full second of silence, so a brief
/// breath does not split the chunk.
const EAGER_PAUSE_SAMPLES: usize = 1000 * RATE / 1000;
/// Past `max_chunk` on a soft-capped profile, a VAD pause (after speech
/// padding) of at least this length cuts at its midpoint.
const SOFT_CAP_PAUSE_SAMPLES: usize = 400 * RATE / 1000;
/// Window before `max_chunk` in which an eager hard cut looks for a pause (or
/// the quietest frame) rather than cutting mid-word.
const EAGER_HARD_CUT_LOOKBACK_SAMPLES: usize = 3 * RATE;
/// Minimum pause length a hard-cut lookback snaps to.
const HARD_CUT_MIN_GAP_SAMPLES: usize = 120 * RATE / 1000;

/// Chunking thresholds in user-facing units, for the debug overlay.
#[derive(Clone, Copy, Debug)]
pub struct ChunkThresholds {
    pub target_secs: f64,
    pub max_chunk_secs: f64,
    pub min_chunk_secs: f64,
    /// Minimum confirmed pause that cuts a live chunk.
    pub pause_secs: f64,
    /// Audio past a cut's window that must be scored before the cut is final
    /// (always the minimum chunk length).
    pub lookahead_secs: f64,
    pub vad_threshold: f32,
    pub vad_neg_threshold: f32,
    pub min_speech_ms: f64,
    pub min_silence_ms: f64,
    pub speech_pad_ms: f64,
}

/// The thresholds [`Chunker`] cuts with for `profile`, so the debug overlay
/// shows the real values instead of a copy that can drift.
pub fn thresholds(profile: ChunkProfile) -> ChunkThresholds {
    ChunkThresholds {
        target_secs: profile.target as f64 / RATE as f64,
        max_chunk_secs: profile.max_chunk as f64 / RATE as f64,
        min_chunk_secs: profile.min_chunk as f64 / RATE as f64,
        pause_secs: profile.pause as f64 / RATE as f64,
        lookahead_secs: profile.min_chunk as f64 / RATE as f64,
        vad_threshold: THRESHOLD,
        vad_neg_threshold: NEG_THRESHOLD,
        min_speech_ms: MIN_SPEECH_SAMPLES as f64 * 1000.0 / RATE as f64,
        min_silence_ms: MIN_SILENCE_SAMPLES as f64 * 1000.0 / RATE as f64,
        speech_pad_ms: SPEECH_PAD_SAMPLES as f64 * 1000.0 / RATE as f64,
    }
}

/// Speech segments, in samples, from per-frame speech probabilities: Silero's
/// `get_speech_timestamps` without a maximum speech length. `samples` is the
/// length of the audio the probabilities score.
pub fn speech_segments(probs: &[f32], frame_samples: usize, samples: usize) -> Vec<Range<usize>> {
    let mut segments: Vec<Range<usize>> = Vec::new();
    let mut triggered = false;
    let mut start = 0;
    let mut temp_end: Option<usize> = None;
    for (i, &prob) in probs.iter().enumerate() {
        let at = i * frame_samples;
        if prob >= THRESHOLD {
            temp_end = None;
            if !triggered {
                triggered = true;
                start = at;
            }
            continue;
        }
        if prob < NEG_THRESHOLD && triggered {
            let end = *temp_end.get_or_insert(at);
            if at - end < MIN_SILENCE_SAMPLES {
                continue;
            }
            if end - start > MIN_SPEECH_SAMPLES {
                segments.push(start..end);
            }
            triggered = false;
            temp_end = None;
        }
    }
    if triggered && samples.saturating_sub(start) > MIN_SPEECH_SAMPLES {
        segments.push(start..samples);
    }

    for i in 0..segments.len() {
        if i == 0 {
            segments[0].start = segments[0].start.saturating_sub(SPEECH_PAD_SAMPLES);
        }
        if i + 1 == segments.len() {
            segments[i].end = (segments[i].end + SPEECH_PAD_SAMPLES).min(samples);
            continue;
        }
        let silence = segments[i + 1].start - segments[i].end;
        let pad = if silence < 2 * SPEECH_PAD_SAMPLES {
            silence / 2
        } else {
            SPEECH_PAD_SAMPLES
        };
        segments[i].end = (segments[i].end + pad).min(samples);
        segments[i + 1].start = segments[i + 1].start.saturating_sub(pad);
    }
    segments
}

/// A place a chunk may end: the middle of a pause.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CutCandidate {
    cut: usize,
    gap_seconds: f64,
}

/// One candidate in the middle of each pause, lead-in and tail included.
fn cut_candidates(segments: &[Range<usize>], samples: usize) -> Vec<CutCandidate> {
    let mut candidates = Vec::new();
    let mut silence_start = 0;
    for segment in segments
        .iter()
        .cloned()
        .chain(std::iter::once(samples..samples))
    {
        if segment.start > silence_start {
            candidates.push(CutCandidate {
                cut: (silence_start + segment.start) / 2,
                gap_seconds: (segment.start - silence_start) as f64 / RATE as f64,
            });
        }
        silence_start = silence_start.max(segment.end);
    }
    candidates
}

/// Greedy, left to right from `from`: each cut is the best-scoring pause in
/// `profile.min_chunk..=profile.max_chunk` after the previous one, preferring
/// long pauses near `profile.target` and ones that leave at least
/// `profile.min_chunk` after them. With no pause, it is a hard cut at
/// `profile.max_chunk`, or halfway when that would leave under `min_chunk`.
/// Audio of `max_chunk` or less is never cut. `candidates` must be in order.
fn plan_cuts(
    candidates: &[CutCandidate],
    samples: usize,
    from: usize,
    profile: ChunkProfile,
) -> Vec<usize> {
    let target_seconds = profile.target as f64 / RATE as f64;
    let mut cuts = Vec::new();
    let mut start = from;
    // Each window starts after the last, so earlier candidates never return.
    let mut first = 0;
    while samples - start > profile.max_chunk {
        while first < candidates.len() && candidates[first].cut < start + profile.min_chunk {
            first += 1;
        }
        // A pause that leaves under `min_chunk` is only used when no other
        // pause will do.
        let mut best: Option<(usize, f64)> = None;
        let mut fallback: Option<(usize, f64)> = None;
        for candidate in candidates[first..]
            .iter()
            .take_while(|candidate| candidate.cut <= start + profile.max_chunk)
        {
            let position = (candidate.cut - start) as f64 / RATE as f64;
            let off_target = if position > target_seconds {
                0.1 * (position - target_seconds)
            } else {
                0.05 * (target_seconds - position)
            };
            let score = candidate.gap_seconds.min(1.0) - off_target;
            if samples - candidate.cut >= profile.min_chunk
                && best.is_none_or(|(_, best)| score > best)
            {
                best = Some((candidate.cut, score));
            }
            if fallback.is_none_or(|(_, fallback)| score > fallback) {
                fallback = Some((candidate.cut, score));
            }
        }
        let hard_cut = if samples - start < profile.max_chunk + profile.min_chunk {
            start + (samples - start) / 2
        } else {
            start + profile.max_chunk
        };
        start = best.or(fallback).map_or(hard_cut, |(cut, _)| cut);
        cuts.push(start);
    }
    cuts
}

/// Makes a fresh scorer for one clip.
pub type MakeScorer = Box<dyn Fn() -> Result<Box<dyn SpeechScorer>> + Send>;

/// Cuts audio into chunks at pauses as it arrives, and hands each back once
/// its cut is certain, so it can be decoded while the user is still
/// speaking. With the same [`ChunkProfile`], a clip pushed all at once is cut
/// exactly as it is live: the same scores and the same plan. Live decoding
/// uses [`AppSettings::live_chunk_profile`](crate::settings::AppSettings::live_chunk_profile)
/// (defaults matching [`ChunkProfile::LIVE`]); batch decoding uses
/// [`ChunkProfile::BATCH`].
///
/// If the audio can't be scored (the VAD fails to load or to run), nothing
/// more is cut and the rest is one chunk: chunking only places cuts, so the
/// audio is still decoded, as it would be without chunking.
pub struct Chunker {
    make_scorer: MakeScorer,
    profile: ChunkProfile,
    /// Made the first time audio has to be scored, so a clip short enough to
    /// be one chunk never loads a VAD.
    scorer: Option<Box<dyn SpeechScorer>>,
    /// The scorer's frame size, once it is made.
    frame_samples: usize,
    /// Set when scoring fails: no more cuts.
    uncut: bool,
    /// Audio from `start` on; everything before it is already in a chunk.
    pending: Vec<f32>,
    /// One speech probability per whole frame from the beginning. Audio is
    /// only scored once a cut has to be planned, so a clip short enough to
    /// be one chunk is never scored.
    probs: Vec<f32>,
    /// Peak amplitude of each scored frame, parallel to `probs`: what the
    /// debug overlay draws as the speech-only waveform.
    frame_peaks: Vec<f32>,
    start: usize,
    len: usize,
}

impl Chunker {
    /// Cuts with the batch profile. `make_scorer` must make a fresh scorer:
    /// scores carry on from what it saw before.
    pub fn new(make_scorer: MakeScorer) -> Self {
        Self::with_profile(make_scorer, ChunkProfile::BATCH)
    }

    /// Cuts with `profile`'s durations.
    pub fn with_profile(make_scorer: MakeScorer, profile: ChunkProfile) -> Self {
        Self {
            make_scorer,
            profile,
            scorer: None,
            frame_samples: 0,
            uncut: false,
            pending: Vec::new(),
            probs: Vec::new(),
            frame_peaks: Vec::new(),
            start: 0,
            len: 0,
        }
    }

    /// The profile cuts are planned with.
    pub fn profile(&self) -> ChunkProfile {
        self.profile
    }

    /// Samples pushed so far, chunked or not. A caller checks this against
    /// the whole recording before trusting the chunks.
    pub fn samples(&self) -> usize {
        self.len
    }

    /// Samples already cut into chunks.
    pub fn cut_samples(&self) -> usize {
        self.start
    }

    /// Samples since the last cut (the pending chunk).
    pub fn pending_samples(&self) -> usize {
        self.len - self.start
    }

    /// Samples the VAD has scored so far.
    pub fn scored_samples(&self) -> usize {
        self.probs.len() * self.frame_samples
    }

    /// One speech probability per scored VAD frame, from the start of the
    /// audio. Empty until the VAD loads.
    pub fn probs(&self) -> &[f32] {
        &self.probs
    }

    /// Peak amplitude of each scored VAD frame, parallel to [`probs`](Self::probs).
    pub fn frame_peaks(&self) -> &[f32] {
        &self.frame_peaks
    }

    /// Samples per VAD frame; 0 until the VAD loads.
    pub fn frame_samples(&self) -> usize {
        self.frame_samples
    }

    /// Whether the VAD has been loaded (it is only made once audio passes
    /// `max_chunk + min_chunk`).
    pub fn vad_loaded(&self) -> bool {
        self.scorer.is_some()
    }

    /// Whether VAD scoring failed; the rest is decoded as one piece.
    pub fn vad_failed(&self) -> bool {
        self.uncut
    }

    /// Adds audio. Returns the chunks whose cuts this made certain, in order.
    /// A whole clip pushed at once is moved in, not copied.
    pub fn push(&mut self, pcm: impl Into<Vec<f32>>) -> Vec<Vec<f32>> {
        let pcm = pcm.into();
        self.len += pcm.len();
        if self.pending.is_empty() {
            self.pending = pcm;
        } else {
            self.pending.extend_from_slice(&pcm);
        }
        if self.uncut {
            return Vec::new();
        }
        if self.profile.eager {
            return self.push_eager();
        }
        let commit = self.profile.max_chunk + self.profile.min_chunk;
        if self.len - self.start <= commit {
            return Vec::new();
        }
        // Plan over whole frames only; a partial one waits for the rest.
        let scored = match self.score(false) {
            Ok(scored) => scored,
            Err(e) => {
                self.stop_cutting(e);
                return Vec::new();
            }
        };
        let segments = speech_segments(&self.probs, self.frame_samples, scored);
        // A pause still open at the end moves its midpoint as it grows: wait
        // for speech.
        if segments.last().map(|segment| segment.end) != Some(scored) {
            return Vec::new();
        }
        // One plan, committed while each cut's whole window plus the lookahead
        // is scored.
        let cuts = plan_cuts(
            &cut_candidates(&segments, scored),
            scored,
            self.start,
            self.profile,
        );
        let mut chunks = Vec::new();
        for cut in cuts {
            if scored - self.start <= commit {
                break;
            }
            chunks.push(self.take_until(cut));
        }
        chunks
    }

    /// Live cuts: score every frame as it arrives, so the VAD view and the
    /// pause tracking are real-time, and cut at the first confirmed pause of
    /// the profile's `pause` once the pending chunk is at least `min_chunk`.
    /// Past `max_chunk` when no `pause` cut fired: a hard-cap profile cuts near
    /// `max_chunk` (snapping back within `hard_cut_lookback` to a short pause or
    /// quiet frame); a soft-cap profile instead waits for a natural pause of
    /// `SOFT_CAP_PAUSE_SAMPLES` and only hard-cuts at `hard_ceiling()`. A pause
    /// cut fires as soon as the VAD confirms it, so the chunk decodes while the
    /// user is still quiet instead of waiting for speech to resume.
    fn push_eager(&mut self) -> Vec<Vec<f32>> {
        let mut chunks = Vec::new();
        loop {
            // Score over whole frames only; a partial one waits for the rest.
            let scored = match self.score(false) {
                Ok(scored) => scored,
                Err(e) => {
                    self.stop_cutting(e);
                    return chunks;
                }
            };
            if scored <= self.start {
                return chunks;
            }
            let pending = scored - self.start;
            let min = self.profile.min_chunk;
            let max = self.profile.max_chunk;
            let hard_ceiling = self.profile.hard_ceiling();
            // The trailing pause of the CURRENT pending chunk: audio since its
            // last speech segment ended. A segment ending before `self.start`
            // (or none at all, e.g. pure leading silence or a <250ms blip that
            // `speech_segments` drops) must not count as a pause after speech:
            // cutting then emits a silence chunk whose speech-gated width is
            // ~0, and blocks the worker decoding silence first.
            let segments = speech_segments(&self.probs, self.frame_samples, scored);
            let speech_end = segments
                .iter()
                .rev()
                .find(|segment| segment.end > self.start)
                .map(|segment| segment.end);
            let pause_cut = speech_end.and_then(|end| {
                let gap = scored.saturating_sub(end);
                (gap >= self.profile.pause && pending >= min)
                    .then(|| (end + gap / 2).max(self.start + min).min(scored))
            });
            let soft_cap_cut = if self.profile.soft_max && pending >= max && speech_end.is_some() {
                self.soft_cap_point(&segments, scored, hard_ceiling)
            } else {
                None
            };
            let cut = match pause_cut.or(soft_cap_cut) {
                Some(cut) => cut,
                None if pending >= hard_ceiling => {
                    self.hard_cut_point(&segments, scored, self.start + hard_ceiling)
                }
                None => return chunks,
            };
            if cut <= self.start {
                return chunks;
            }
            chunks.push(self.take_until(cut));
        }
    }

    /// Cuts what is left and returns the remaining chunks, in order. Nothing
    /// more is pushed after.
    pub fn finish(&mut self) -> Vec<Vec<f32>> {
        if self.profile.eager {
            // Score the zero-padded tail so the VAD view covers the whole clip;
            // what is left decodes as one last chunk.
            if !self.uncut && self.len > self.start {
                if let Err(e) = self.score(true) {
                    self.stop_cutting(e);
                }
            }
            if self.len <= self.start {
                return Vec::new();
            }
            // A tail after a cut with no speech in it is trailing silence (the
            // second half of the pause that cut the previous chunk, or the
            // silence after the last utterance). Decoding it alone makes
            // models hallucinate ("Thank you." on Cohere), so drop it; the
            // samples stay counted in `samples()`.
            if self.start > 0 && !self.uncut && !self.has_speech_after(self.start) {
                debug!(
                    "Dropping {:.2}s of trailing silence after the last chunk",
                    seconds(self.len - self.start)
                );
                self.start = self.len;
                return Vec::new();
            }
            return vec![self.take_until(self.len)];
        }
        let mut chunks = Vec::new();
        if !self.uncut && self.len - self.start > self.profile.max_chunk {
            match self.score(true) {
                Ok(_) => {
                    let segments = speech_segments(&self.probs, self.frame_samples, self.len);
                    let cuts = plan_cuts(
                        &cut_candidates(&segments, self.len),
                        self.len,
                        self.start,
                        self.profile,
                    );
                    for cut in cuts {
                        chunks.push(self.take_until(cut));
                    }
                }
                Err(e) => self.stop_cutting(e),
            }
        }
        if self.len > self.start {
            chunks.push(self.take_until(self.len));
        }
        chunks
    }

    /// Scores every frame not yet scored, making the scorer first if this is
    /// the first time: whole frames only, or with `pad_last` the partial last
    /// frame too, zero padded. Returns how many samples are scored.
    fn score(&mut self, pad_last: bool) -> Result<usize> {
        if self.scorer.is_none() {
            // Nothing is cut before the first score, so a fresh scorer starts
            // at the first sample, as it must.
            debug_assert!(self.start == 0 && self.probs.is_empty());
            let scorer = (self.make_scorer)()?;
            self.frame_samples = scorer.frame_samples();
            assert!(self.frame_samples > 0, "VAD frame size must be non-zero");
            self.scorer = Some(scorer);
        }
        let scorer = self.scorer.as_mut().expect("the scorer was made above");
        let frame = self.frame_samples;
        let scored = self.probs.len() * frame;
        // Cuts only fall in scored audio, so its unscored rest is pending.
        let from = scored - self.start;
        let whole = (self.len - scored) / frame * frame;
        if whole > 0 {
            let audio = &self.pending[from..from + whole];
            self.probs.extend(scorer.score(audio)?);
            self.frame_peaks.extend(
                audio
                    .chunks(frame)
                    .map(|f| f.iter().fold(0.0f32, |max, &s| max.max(s.abs()))),
            );
        }
        if pad_last && self.len > scored + whole {
            let mut tail = self.pending[from + whole..].to_vec();
            let real = tail.len();
            tail.resize(frame, 0.0);
            self.probs.extend(scorer.score(&tail)?);
            self.frame_peaks
                .push(tail[..real].iter().fold(0.0f32, |max, &s| max.max(s.abs())));
            return Ok(self.len);
        }
        Ok(scored + whole)
    }

    /// Soft-cap cut once past `max_chunk`: the latest pause midpoint within
    /// `hard_cut_lookback` of the current audio (never before `min_chunk` or
    /// after `hard_ceiling`) whose VAD gap reaches `SOFT_CAP_PAUSE_SAMPLES`.
    /// `None` while speech keeps running without such a break, so the caller
    /// keeps buffering up to `hard_ceiling` instead of cutting mid-phrase.
    fn soft_cap_point(
        &self,
        segments: &[Range<usize>],
        scored: usize,
        hard_ceiling: usize,
    ) -> Option<usize> {
        if self.frame_samples == 0 {
            return None;
        }
        let hi = scored.min(self.start + hard_ceiling);
        let lo = (self.start + self.profile.max_chunk)
            .saturating_sub(self.profile.hard_cut_lookback)
            .max(self.start + self.profile.min_chunk)
            .min(hi);
        cut_candidates(segments, scored)
            .into_iter()
            .filter(|c| {
                c.cut >= lo
                    && c.cut <= hi
                    && c.gap_seconds * RATE as f64 >= SOFT_CAP_PAUSE_SAMPLES as f64
            })
            .map(|c| c.cut)
            .max()
    }

    /// Hard cut when no pause cut fired: within the `hard_cut_lookback` window
    /// ending at `hi` (the profile's hard ceiling), cut at the latest pause
    /// midpoint long enough to be a real gap (avoids splitting a word and
    /// leaves a healthier final tail), or at the quietest VAD frame when speech
    /// runs without pauses. Ties on energy go to the point closest to `hi`.
    fn hard_cut_point(&self, segments: &[Range<usize>], scored: usize, hi: usize) -> usize {
        let lo = hi
            .saturating_sub(self.profile.hard_cut_lookback)
            .max(self.start + self.profile.min_chunk);
        if lo >= hi || self.frame_samples == 0 {
            return hi;
        }
        if let Some(cut) = cut_candidates(segments, scored)
            .into_iter()
            .filter(|c| {
                c.cut >= lo
                    && c.cut <= hi
                    && c.gap_seconds * RATE as f64 >= HARD_CUT_MIN_GAP_SAMPLES as f64
            })
            .map(|c| c.cut)
            .max()
        {
            return cut;
        }
        // No pause in the window: pick the frame with the lowest short-window
        // peak energy (3-frame average, so a single transient doesn't win).
        let frame = self.frame_samples;
        let i0 = lo.div_ceil(frame);
        let i1 = (hi / frame).min(self.frame_peaks.len());
        if i0 >= i1 {
            return hi;
        }
        let avg_at = |i: usize| {
            let a = i.saturating_sub(1);
            let b = (i + 2).min(self.frame_peaks.len());
            self.frame_peaks[a..b].iter().sum::<f32>() / (b - a) as f32
        };
        let mut best = i1 - 1;
        for i in (i0..i1).rev() {
            if avg_at(i) < avg_at(best) {
                best = i;
            }
        }
        (best * frame + frame / 2).clamp(lo, hi)
    }

    /// Whether the scored audio after `from` contains a real stretch of speech
    /// (at least `MIN_SPEECH_SAMPLES` of overlap with a speech segment). A bare
    /// `segment.end > from` also matched a segment ending 1 ms after `from`
    /// once its 30 ms speech pad is added, letting a 0.2 s silence-only tail
    /// through to hallucinate ("Thank you." on Cohere).
    fn has_speech_after(&self, from: usize) -> bool {
        if self.probs.is_empty() {
            return false;
        }
        speech_segments(&self.probs, self.frame_samples, self.len)
            .iter()
            .any(|segment| {
                segment
                    .end
                    .min(self.len)
                    .saturating_sub(segment.start.max(from))
                    >= MIN_SPEECH_SAMPLES
            })
    }

    /// Scoring failed: nothing more is cut, so the rest is one chunk.
    fn stop_cutting(&mut self, e: anyhow::Error) {
        warn!(
            "Voice activity detection failed at {:.1}s; decoding the rest in one piece: {:#}",
            seconds(self.len),
            e
        );
        self.uncut = true;
    }

    fn take_until(&mut self, cut: usize) -> Vec<f32> {
        debug!(
            "Long-form chunk: {:.1}-{:.1}s",
            seconds(self.start),
            seconds(cut)
        );
        let chunk = self.pending.drain(..cut - self.start).collect();
        self.start = cut;
        chunk
    }
}

/// Scripts written without spaces between words, and CJK punctuation.
static UNSPACED: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Bopomofo}\p{Thai}\p{Lao}\p{Khmer}\p{Myanmar}\x{3000}-\x{303f}\x{ff00}-\x{ffef}]",
    )
    .unwrap()
});

fn is_unspaced(c: char) -> bool {
    UNSPACED.is_match(c.encode_utf8(&mut [0; 4]))
}

/// Chunk texts in order: a space between two chunks unless either side is
/// unspaced script.
pub fn join_transcripts<S: AsRef<str>>(texts: &[S]) -> String {
    let mut joined = String::new();
    let mut last: Option<char> = None;
    for text in texts {
        let text = text.as_ref().trim();
        let Some(first) = text.chars().next() else {
            continue;
        };
        if last.is_some_and(|last| !is_unspaced(last) && !is_unspaced(first)) {
            joined.push(' ');
        }
        joined.push_str(text);
        last = text.chars().last();
    }
    joined
}

fn seconds(samples: usize) -> f64 {
    samples as f64 / RATE as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_toolkit::vad::{VadFrame, VoiceActivityDetector};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const FRAME: usize = 512;

    fn s(seconds: f64) -> usize {
        (seconds * RATE as f64).round() as usize
    }

    /// Frame probabilities: speech everywhere except the given pauses, in seconds.
    fn probs_with_pauses(seconds: f64, pauses: &[(f64, f64)]) -> Vec<f32> {
        (0..s(seconds) / FRAME)
            .map(|i| {
                let at = (i * FRAME) as f64 / RATE as f64;
                if pauses.iter().any(|&(start, end)| at >= start && at < end) {
                    0.0
                } else {
                    1.0
                }
            })
            .collect()
    }

    /// Cut positions, in tenths of a second.
    fn plan(seconds: f64, pauses: &[(f64, f64)]) -> Vec<f64> {
        let samples = s(seconds);
        let segments = speech_segments(&probs_with_pauses(seconds, pauses), FRAME, samples);
        plan_cuts(
            &cut_candidates(&segments, samples),
            samples,
            0,
            ChunkProfile::BATCH,
        )
        .into_iter()
        .map(|cut| (cut as f64 / RATE as f64 * 10.0).round() / 10.0)
        .collect()
    }

    fn lengths(chunks: &[Vec<f32>]) -> Vec<usize> {
        chunks.iter().map(Vec::len).collect()
    }

    /// Where chunks end, except the last, in tenths of a second.
    fn cuts(chunks: &[Vec<f32>]) -> Vec<f64> {
        let mut end = 0;
        chunks[..chunks.len().saturating_sub(1)]
            .iter()
            .map(|chunk| {
                end += chunk.len();
                (end as f64 / RATE as f64 * 10.0).round() / 10.0
            })
            .collect()
    }

    #[test]
    fn cuts_prefer_long_pauses_near_30s() {
        assert!(
            plan(40.0, &[(20.0, 21.0)]).is_empty(),
            "40 s or less is never cut"
        );
        // A 1 s pause at 28-29 s beats a short one right at 30 s; 41.5 s
        // remain, so cut again.
        assert_eq!(
            plan(70.0, &[(28.0, 29.0), (30.0, 30.2), (55.0, 56.0)]),
            vec![28.5, 55.5]
        );
        // Without any pause, cuts are hard 40 s ones.
        assert_eq!(plan(100.0, &[]), vec![40.0, 80.0]);
        // A pause under 5 s in is never used.
        assert_eq!(plan(60.0, &[(2.0, 3.0)]), vec![40.0]);
    }

    #[test]
    fn cuts_avoid_leaving_a_short_last_chunk() {
        // The pause at 38 s would leave 4 s, so the weaker one at 10 s wins.
        assert_eq!(plan(42.0, &[(9.8, 10.2), (37.5, 38.5)]), vec![10.0]);
        // Without a pause, a short rest is split evenly instead of cut at 40 s.
        assert_eq!(plan(84.0, &[]), vec![40.0, 62.0]);
        // A pause that leaves a short rest still beats cutting mid-speech.
        assert_eq!(plan(40.5, &[(38.8, 39.2)]), vec![39.0]);
    }

    #[test]
    fn joins_put_spaces_only_between_spaced_scripts() {
        assert_eq!(
            join_transcripts(&[" Hello there. ", "", "General Kenobi."]),
            "Hello there. General Kenobi."
        );
        assert_eq!(
            join_transcripts(&["今天天气很好。", "我们去公园吧。"]),
            "今天天气很好。我们去公园吧。"
        );
        assert_eq!(join_transcripts(&["I said", "你好"]), "I said你好");
        assert_eq!(
            join_transcripts(&["안녕하세요.", "반갑습니다."]),
            "안녕하세요. 반갑습니다."
        );
        // CJK Extension B, outside the Basic Multilingual Plane.
        assert_eq!(join_transcripts(&["你好𠀀", "我们"]), "你好𠀀我们");
    }

    /// Scores each frame with its first sample, so a test clip carries its
    /// own probabilities. Counts the frames it scores, and fails on the
    /// `fail_on`th call (from 0).
    struct ScriptedScorer {
        scored: Arc<AtomicUsize>,
        calls: usize,
        fail_on: Option<usize>,
    }

    impl VoiceActivityDetector for ScriptedScorer {
        fn push_frame<'a>(&'a mut self, _frame: &'a [f32]) -> Result<VadFrame<'a>> {
            unreachable!("chunking only scores")
        }

        fn frame_samples(&self) -> usize {
            FRAME
        }
    }

    impl SpeechScorer for ScriptedScorer {
        fn score(&mut self, frames: &[f32]) -> Result<Vec<f32>> {
            assert!(frames.len().is_multiple_of(FRAME), "whole frames only");
            self.calls += 1;
            if self.fail_on == Some(self.calls - 1) {
                anyhow::bail!("scripted VAD failure");
            }
            self.scored
                .fetch_add(frames.len() / FRAME, Ordering::Relaxed);
            Ok(frames.chunks(FRAME).map(|frame| frame[0]).collect())
        }
    }

    /// How many scorers a chunker made, and how many frames they scored.
    #[derive(Clone, Default)]
    struct Counts {
        made: Arc<AtomicUsize>,
        scored: Arc<AtomicUsize>,
    }

    fn scripted(fail_on: Option<usize>) -> (Chunker, Counts) {
        let counts = Counts::default();
        let make = {
            let counts = counts.clone();
            move || {
                counts.made.fetch_add(1, Ordering::Relaxed);
                let scorer = ScriptedScorer {
                    scored: Arc::clone(&counts.scored),
                    calls: 0,
                    fail_on,
                };
                Ok(Box::new(scorer) as Box<dyn SpeechScorer>)
            }
        };
        (Chunker::new(Box::new(make)), counts)
    }

    fn chunker() -> (Chunker, Counts) {
        scripted(None)
    }

    /// Audio whose every frame holds its own probability.
    fn clip(probs: &[f32]) -> Vec<f32> {
        probs.iter().flat_map(|&p| [p; FRAME]).collect()
    }

    /// 100 s of audio, with pauses at 29-30 s and 58-59 s.
    fn long_clip() -> Vec<f32> {
        clip(&probs_with_pauses(100.0, &[(29.0, 30.0), (58.0, 59.0)]))
    }

    #[test]
    fn live_chunks_arrive_before_the_end_at_the_same_cuts() {
        // A partial last frame, scored padded.
        let mut pcm = long_clip();
        pcm.extend([1.0; 100]);
        let (mut once, _) = chunker();
        let mut offline = once.push(&pcm[..]);
        offline.extend(once.finish());
        // The pauses' midpoints, then the 41.5 s left split evenly.
        assert_eq!(cuts(&offline), vec![29.5, 58.5, 79.3]);

        // Pieces that split frames, as the recorder's do.
        let (mut chunker, counts) = chunker();
        let mut live = Vec::new();
        for piece in pcm.chunks(FRAME * 3 + 7) {
            live.extend(chunker.push(piece));
        }
        // A cut is made whenever more than 45 s is waiting: 2 of the 4 chunks
        // before the end.
        assert_eq!(live.len(), 2, "chunks are ready while audio still arrives");
        live.extend(chunker.finish());
        assert_eq!(lengths(&live), lengths(&offline));
        assert_eq!(live.concat(), pcm, "every sample once, in order");

        // One stateful scorer for the clip, scoring each frame once.
        assert_eq!(counts.made.load(Ordering::Relaxed), 1);
        assert_eq!(
            counts.scored.load(Ordering::Relaxed),
            pcm.len().div_ceil(FRAME)
        );
    }

    #[test]
    fn live_profile_hard_cuts_at_max_without_a_long_pause() {
        // Speech with half-second pauses every 6 s: no pause reaches the
        // 1.5 s eager-pause threshold, so chunks are the 10 s hard cuts.
        let pauses: Vec<(f64, f64)> = (1..=6)
            .map(|k| (k as f64 * 6.0 - 0.5, k as f64 * 6.0))
            .collect();
        let pcm = clip(&probs_with_pauses(40.0, &pauses));
        let counts = Counts::default();
        let make = {
            let counts = counts.clone();
            move || {
                counts.made.fetch_add(1, Ordering::Relaxed);
                Ok(Box::new(ScriptedScorer {
                    scored: Arc::clone(&counts.scored),
                    calls: 0,
                    fail_on: None,
                }) as Box<dyn SpeechScorer>)
            }
        };
        let mut chunker = Chunker::with_profile(Box::new(make), ten_sec_profile(0.0));
        let mut live = Vec::new();
        let mut first_cut_at = None;
        for piece in pcm.chunks(FRAME) {
            let out = chunker.push(piece);
            if !out.is_empty() && first_cut_at.is_none() {
                first_cut_at = Some(chunker.samples() as f64 / RATE as f64);
            }
            live.extend(out);
        }
        // The first chunk is handed over at the profile's max (10 s), long
        // before the 40 s clip ends, and the rest follow during recording.
        let first_cut_at = first_cut_at.expect("a cut while recording");
        assert!(
            (10.0..=10.1).contains(&first_cut_at),
            "first cut at {first_cut_at}s"
        );
        live.extend(chunker.finish());
        let secs: Vec<f64> = lengths(&live)
            .iter()
            .map(|&n| n as f64 / RATE as f64)
            .collect();
        assert_eq!(live.len(), 4, "{secs:?}");
        assert!(
            secs.iter().all(|&s| (9.95..=10.05).contains(&s)),
            "{secs:?}"
        );
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn live_hard_cut_snaps_back_to_a_short_pause_within_lookback() {
        // A 0.4 s pause at 7.8–8.2 s is below the 1.5 s eager pause threshold,
        // so no pause cut fires at 8.2 s. At max (10 s), lookback (3 s) reaches
        // back to 7 s and cuts at the pause midpoint (8.0 s) instead of 10 s.
        // The remaining 6 s stays under max and is emitted at finish.
        let pcm = clip(&probs_with_pauses(14.0, &[(7.8, 8.2)]));
        let mut chunker = chunker_with(ten_sec_profile(3.0));
        let mut live = Vec::new();
        for piece in pcm.chunks(FRAME) {
            live.extend(chunker.push(piece));
        }
        assert_eq!(live.len(), 1);
        let first = live[0].len() as f64 / RATE as f64;
        assert!(
            (7.9..=8.1).contains(&first),
            "first chunk cut at pause midpoint {first}s, expected ~8.0s"
        );
        live.extend(chunker.finish());
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn finish_drops_tail_with_only_sliver_speech_overlap() {
        // Speech runs from 0 to 10.05 s and then silence: after a 10.0 s hard
        // cut the tail has only ~0.08 s of (padded) speech overlap, below
        // MIN_SPEECH_SAMPLES, so it must not be decoded as a tiny last chunk.
        let pcm = clip(&probs_with_pauses(11.0, &[(10.05, 11.0)]));
        let mut chunker = Chunker::with_profile(
            Box::new(|| {
                Ok(Box::new(ScriptedScorer {
                    scored: Arc::new(AtomicUsize::new(0)),
                    calls: 0,
                    fail_on: None,
                }) as Box<dyn SpeechScorer>)
            }),
            ten_sec_profile(0.0),
        );
        let mut live = Vec::new();
        for piece in pcm.chunks(FRAME) {
            live.extend(chunker.push(piece));
        }
        assert_eq!(live.len(), 1, "one hard cut at 10 s");
        live.extend(chunker.finish());
        assert_eq!(live.len(), 1, "sliver-overlap silence tail is dropped");
    }

    #[test]
    fn live_pause_threshold_is_configurable() {
        // The same speech with a 0.5 s custom pause threshold cuts at a one
        // second pause instead of waiting for the default 1.5 s or the 10 s
        // max.
        let pcm = clip(&probs_with_pauses(9.0, &[(4.0, 5.0)]));
        let profile = ChunkProfile::LIVE.with_pause(0.5);
        let mut chunker = Chunker::with_profile(
            Box::new(|| {
                Ok(Box::new(ScriptedScorer {
                    scored: Arc::new(AtomicUsize::new(0)),
                    calls: 0,
                    fail_on: None,
                }) as Box<dyn SpeechScorer>)
            }),
            profile,
        );
        let mut live = Vec::new();
        for piece in pcm.chunks(FRAME) {
            live.extend(chunker.push(piece));
        }
        assert_eq!(
            live.len(),
            1,
            "cuts at the 1 s pause with a 0.5 s threshold"
        );
        let first = live[0].len() as f64 / RATE as f64;
        assert!(
            (4.2..=4.4).contains(&first),
            "first chunk is {first}s, expected the pause midpoint (4.25 s)"
        );
        live.extend(chunker.finish());
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn live_cuts_at_the_default_one_second_pause() {
        // Four seconds of speech, two seconds of silence, then speech again:
        // the 1.0 s pause threshold cuts once 1 s of silence is confirmed, at
        // the midpoint of the silence so far (~4.53 s).
        let pcm = clip(&probs_with_pauses(9.0, &[(4.0, 6.0)]));
        let mut chunker = live_chunker();
        let mut live = Vec::new();
        for frame in pcm.chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert_eq!(live.len(), 1, "cut while recording at the long pause");
        let first = live[0].len() as f64 / RATE as f64;
        assert!(
            (4.5..=4.56).contains(&first),
            "first chunk is {first}s, expected ~4.53s"
        );
        live.extend(chunker.finish());
        assert_eq!(live.len(), 2, "the remaining speech is the last chunk");
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn live_ignores_brief_pauses_under_one_second() {
        // An 0.8 s pause in the middle of speech is shorter than the 1.0 s
        // eager pause threshold, so nothing cuts before max (25 s).
        let pcm = clip(&probs_with_pauses(8.0, &[(4.0, 4.8)]));
        let mut chunker = live_chunker();
        let mut live = Vec::new();
        for frame in pcm.chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert!(
            live.is_empty(),
            "a sub-second pause must not cut before max"
        );
        live.extend(chunker.finish());
        assert_eq!(lengths(&live), vec![pcm.len()]);
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn soft_max_past_soft_cap_waits_for_short_natural_pause() {
        // Continuous speech from 0 to 26 s: max is 25 s, but with `soft_max` a
        // long-form chunk must NOT hard-cut at 25 s while the user is talking.
        let pcm = clip(&probs_with_pauses(32.0, &[(26.0, 26.6)]));
        let profile = ChunkProfile::from_secs(12.0, 25.0, 2.5)
            .with_pause(1.0)
            .with_soft_max(40.0);
        let mut chunker = chunker_with(profile);
        assert_eq!(chunker.profile().hard_ceiling(), s(40.0));
        let mut live = Vec::new();
        for frame in pcm[..s(26.0)].chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert!(live.is_empty(), "no cut past the 25 s soft cap mid-speech");
        // Then a 0.6 s pause (shorter than the 1.0 s pause threshold, but over
        // the 0.4 s soft-cap pause): it must cut DURING the pause, not at 25 s.
        let mut cut_seen_at = None;
        for frame in pcm[s(26.0)..].chunks(FRAME) {
            let out = chunker.push(frame);
            if !out.is_empty() && cut_seen_at.is_none() {
                cut_seen_at = Some(chunker.samples());
            }
            live.extend(out);
        }
        let cut_seen_at = cut_seen_at.expect("soft-cap pause cut");
        assert!(
            cut_seen_at < s(26.6),
            "cut fired while still silent (at {}s, pause ends at 26.6s)",
            cut_seen_at as f64 / RATE as f64
        );
        let first = live[0].len() as f64 / RATE as f64;
        assert!((25.9..=26.5).contains(&first), "first chunk {first}s");
        live.extend(chunker.finish());
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn soft_max_catches_a_pause_straddling_the_soft_cap() {
        // A 0.6 s pause from 24.7 to 25.3 s straddles the 25 s soft cap and is
        // below the 1.0 s early pause threshold; cutting once past 25 s should
        // land on that pause midpoint (~25.0 s) rather than waiting on.
        let pcm = clip(&probs_with_pauses(30.0, &[(24.7, 25.3)]));
        let profile = ChunkProfile::from_secs(12.0, 25.0, 2.5)
            .with_pause(1.0)
            .with_soft_max(40.0);
        let mut chunker = chunker_with(profile);
        let mut live = Vec::new();
        for frame in pcm.chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert_eq!(live.len(), 1, "one chunk cut around the straddling pause");
        let first = live[0].len() as f64 / RATE as f64;
        assert!((24.6..=25.4).contains(&first), "first chunk {first}s");
        live.extend(chunker.finish());
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn soft_max_keeps_hard_cap_for_nonstop_speech() {
        // Never even a 0.4 s pause for 45 s: the hard ceiling at 40 s still
        // bounds the chunk via the hard-cut fallback (quietest frame here).
        let pcm = clip(&probs_with_pauses(45.0, &[]));
        let profile = ChunkProfile::from_secs(12.0, 25.0, 2.5)
            .with_pause(1.0)
            .with_soft_max(40.0);
        let mut chunker = chunker_with(profile);
        let mut live = Vec::new();
        for frame in pcm[..s(39.5)].chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert!(
            live.is_empty(),
            "still waiting before the 40 s hard ceiling"
        );
        let mut first_at_samples = None;
        for frame in pcm[s(39.5)..].chunks(FRAME) {
            let out = chunker.push(frame);
            if !out.is_empty() && first_at_samples.is_none() {
                first_at_samples = Some(chunker.samples());
            }
            live.extend(out);
        }
        let first_at_samples = first_at_samples.expect("hard cap cuts");
        assert!(
            (s(40.0)..=s(40.2)).contains(&first_at_samples),
            "hard cap emitted chunk at {}s",
            first_at_samples as f64 / RATE as f64
        );
        let first = live[0].len() as f64 / RATE as f64;
        assert!((39.5..=40.0).contains(&first), "first chunk {first}s");
        live.extend(chunker.finish());
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn hard_cap_profile_still_hard_cuts_at_max() {
        // Non-soft profile (non-long-form models): max is still a hard cap.
        let pcm = clip(&probs_with_pauses(28.0, &[]));
        let profile = ChunkProfile::from_secs(12.0, 25.0, 2.5)
            .with_pause(1.0)
            .with_hard_cut_lookback(0.0);
        assert!(!profile.soft_max);
        assert_eq!(profile.hard_ceiling(), s(25.0));
        let mut chunker = chunker_with(profile);
        let mut live = Vec::new();
        for frame in pcm.chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].len(), s(25.0));
        live.extend(chunker.finish());
        assert_eq!(live.concat(), pcm);
    }

    #[test]
    fn live_drops_trailing_silence_chunk() {
        // Two seconds of speech, then silence: the pause cuts one chunk and
        // the silence left for the end must not be decoded as its own chunk
        // (a silence-only chunk makes Cohere hallucinate "Thank you.").
        let mut pcm = clip(&vec![1.0; s(2.0) / FRAME]);
        pcm.extend(clip(&vec![0.0; s(2.0) / FRAME]));
        let mut chunker = live_chunker();
        let mut live = Vec::new();
        for frame in pcm.chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert_eq!(live.len(), 1, "one chunk cut at the long pause");
        live.extend(chunker.finish());
        assert_eq!(live.len(), 1, "trailing silence is not a chunk");
        assert!(
            (s(2.4)..=s(2.65)).contains(&live[0].len()),
            "the cut chunk keeps the speech and half the 1.0 s pause, got {}",
            live[0].len()
        );
        assert_eq!(
            chunker.samples(),
            pcm.len(),
            "dropped silence still counts as recorded audio"
        );
        assert_eq!(live[0][..], pcm[..live[0].len()]);
    }

    fn live_chunker() -> Chunker {
        chunker_with(ChunkProfile::LIVE)
    }

    fn chunker_with(profile: ChunkProfile) -> Chunker {
        Chunker::with_profile(
            Box::new(|| {
                Ok(Box::new(ScriptedScorer {
                    scored: Arc::new(AtomicUsize::new(0)),
                    calls: 0,
                    fail_on: None,
                }) as Box<dyn SpeechScorer>)
            }),
            profile,
        )
    }

    fn ten_sec_profile(lookback_secs: f64) -> ChunkProfile {
        ChunkProfile::from_secs(6.0, 10.0, 2.5)
            .with_pause(1.5)
            .with_hard_cut_lookback(lookback_secs)
    }

    #[test]
    fn live_does_not_cut_leading_silence_at_a_pause() {
        let mut pcm = clip(&vec![0.0; s(5.0) / FRAME]);
        pcm.extend(clip(&vec![1.0; s(2.0) / FRAME]));
        pcm.extend(clip(&vec![0.0; s(2.0) / FRAME]));
        let mut chunker = live_chunker();
        let mut live = Vec::new();
        for frame in pcm.chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert_eq!(
            live.len(),
            1,
            "one cut after the speech, none during silence"
        );
        // The cut lands in the pause after the 2 s utterance, so the chunk's
        // speech spans the whole utterance rather than a tiny sliver at 0 s.
        assert!(live[0].len() > s(2.0), "chunk len {}", live[0].len());
        live.extend(chunker.finish());
        // The silence left after the cut is not a chunk of its own.
        assert_eq!(live.len(), 1);
        assert_eq!(live[0][..], pcm[..live[0].len()]);
    }

    #[test]
    fn live_does_not_pause_cut_a_short_blip_chunk() {
        // A 150 ms sound is below MIN_SPEECH_SAMPLES (250 ms), so
        // `speech_segments` returns no segment for it. It must not trigger a
        // `min_chunk` pause cut at 1.5 s with only ~0.15 s of speech.
        let mut pcm = clip(&vec![0.0; s(1.0) / FRAME]);
        pcm.extend(clip(&vec![1.0; s(0.15) / FRAME]));
        pcm.extend(clip(&vec![0.0; s(2.0) / FRAME]));
        let mut chunker = live_chunker();
        let mut live = Vec::new();
        for frame in pcm.chunks(FRAME) {
            live.extend(chunker.push(frame));
        }
        assert!(
            live.is_empty(),
            "no pause cut without a confirmed speech segment"
        );
        live.extend(chunker.finish());
        assert_eq!(live.concat(), pcm, "every sample once, in order");
    }

    #[test]
    fn live_cuts_wait_for_a_pause_to_end() {
        // At 45 s the pause so far is 34-45 s, a cut at 39.5 s; the whole
        // pause's midpoint, 42 s, is out of reach, so the plan cuts at 40 s.
        let pcm = clip(&probs_with_pauses(90.0, &[(34.0, 50.0)]));
        let planned = vec![s(40.0), s(40.0), pcm.len() - s(80.0)];

        let (mut chunker, _) = chunker();
        let mut live = Vec::new();
        for piece in pcm.chunks(16 * FRAME) {
            live.extend(chunker.push(piece));
        }
        live.extend(chunker.finish());
        assert_eq!(lengths(&live), planned);
    }

    #[test]
    fn audio_that_is_one_chunk_never_loads_a_vad() {
        let probs = probs_with_pauses(40.0, &[(20.0, 21.0)]);
        let pcm = clip(&probs);
        let (mut chunker, counts) = chunker();
        for frame in pcm.chunks(FRAME) {
            assert!(chunker.push(frame).is_empty());
        }
        assert_eq!(lengths(&chunker.finish()), vec![pcm.len()]);
        assert_eq!(counts.made.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_vad_failure_leaves_the_rest_in_one_piece() {
        // The VAD fails on its second score, after the first chunk is out.
        let pcm = long_clip();
        let (mut chunker, _) = scripted(Some(1));
        let mut chunks = Vec::new();
        for frame in pcm.chunks(FRAME) {
            chunks.extend(chunker.push(frame));
        }
        assert_eq!(chunks.len(), 1);
        chunks.extend(chunker.finish());
        assert_eq!(cuts(&chunks), vec![29.5]);
        assert_eq!(chunks.concat(), pcm, "no audio lost");
    }
}
