//! Headless benchmark of the live long-form chunked decode over a WAV clip.
//!
//! The clip is fed to the chunker frame by frame (16 ms, as the recorder
//! delivers it) as fast as the decoder consumes it — no real-time pacing —
//! and a simulated clock reports what the live path would have felt like:
//! when each chunk was cut, how long it took to decode, how far the decoder
//! fell behind the audio while recording, and how long after you stop talking
//! the final text is ready.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use transcribe_cpp::{RunOptions, Transcript};

use super::chunked::PendingSetup;
use super::{RunSetup, TranscriptionManager};
use crate::audio_toolkit::chunking::{self, ChunkProfile, Chunker};
use crate::audio_toolkit::read_wav_samples;
use crate::cli::CliArgs;
use crate::managers::audio::create_detector;
use crate::settings::{get_settings, VadBackend};

const RATE: f64 = 16_000.0;
/// The recorder hands the live worker 16 ms frames (256 samples at 16 kHz).
const FEED_FRAME: usize = 256;

/// Extra audio fed to the decoder around each chunk's cut: `prev_secs` from
/// the end of the previous chunk, `next_secs` from the start of the next one.
/// Text from the overlapped region is deduplicated when chunks are joined.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct OverlapSpec {
    #[serde(default)]
    pub prev_secs: f64,
    #[serde(default)]
    pub next_secs: f64,
}

/// How the overlapped chunk texts merged.
#[derive(Clone, Debug, Default, Serialize)]
pub struct StitchSummary {
    /// `timestamps` (word times assign each word to its chunk's core span),
    /// `text` (suffix/prefix dedupe fallback), or empty for no overlap.
    pub mode: String,
    /// Boundaries between adjacent chunks.
    pub boundaries: usize,
    /// Text mode: boundaries where at least one duplicated unit was matched.
    /// Timestamp mode: boundaries handled by word times.
    pub matched_boundaries: usize,
    /// Text mode: boundaries with overlapped audio where nothing matched.
    pub unmatched_boundaries: usize,
    /// Text mode: units removed from later chunks' prefixes in total.
    pub matched_units: usize,
    /// Text mode: rough number of units the overlapped audio could hold.
    pub expected_units: usize,
    /// Timestamp mode: words kept in their chunk's core span.
    pub words_kept: usize,
    /// Timestamp mode: words outside the core span (from overlap context).
    pub words_dropped: usize,
}

/// One chunk of the benchmarked live decode.
#[derive(Clone, Debug, Serialize)]
pub struct ChunkBench {
    pub index: u32,
    pub start_secs: f64,
    pub end_secs: f64,
    /// Audio clock time at which the chunk was handed to the decoder (the
    /// moment its cut became certain while the recording kept going).
    pub emitted_at_secs: f64,
    /// Simulated wall-clock time at which its decode began.
    pub decode_started_at_secs: f64,
    pub decode_ms: u64,
    /// Audio seconds per wall-clock second for this chunk.
    pub realtime_factor: f64,
    /// Simulated wall-clock time at which its text was ready.
    pub done_at_secs: f64,
    pub chars: usize,
    /// Audio span actually decoded, including overlap context (seconds).
    pub input_start_secs: f64,
    pub input_end_secs: f64,
    /// When the decode input was complete: the cut was certain and any
    /// lookahead audio had been recorded.
    pub ready_at_secs: f64,
    /// Units removed from this chunk's prefix as duplicates of the previous
    /// chunk's text.
    pub deduped_units: usize,
}

/// Level statistics of the clip, in dBFS (0 = full scale).
#[derive(Clone, Debug, Serialize)]
pub struct AudioStats {
    pub peak_dbfs: f64,
    pub rms_dbfs: f64,
    /// RMS of the quietest tenth of 50 ms windows: the noise floor.
    pub floor_dbfs: f64,
}

/// What the chunker's VAD saw in the clip.
#[derive(Clone, Debug, Serialize)]
pub struct VadStats {
    pub backend: String,
    pub frame_ms: f64,
    pub frames: usize,
    pub speech_secs: f64,
    pub silence_secs: f64,
    pub prob_mean: f64,
    pub prob_p10: f64,
    pub prob_p50: f64,
    pub prob_p90: f64,
    /// Durations of the pauses between speech segments, in seconds.
    pub pauses_secs: Vec<f64>,
    /// Durations of the detected speech segments, in seconds.
    pub speech_segments_secs: Vec<f64>,
    /// Silence before the first and after the last speech segment, in seconds.
    pub leading_silence_secs: f64,
    pub trailing_silence_secs: f64,
}

impl VadStats {
    fn skipped(backend: VadBackend) -> Self {
        Self {
            backend: match backend {
                VadBackend::Silero => "silero".to_string(),
                VadBackend::Earshot => "earshot".to_string(),
            },
            frame_ms: 0.0,
            frames: 0,
            speech_secs: 0.0,
            silence_secs: 0.0,
            prob_mean: 0.0,
            prob_p10: 0.0,
            prob_p50: 0.0,
            prob_p90: 0.0,
            pauses_secs: Vec::new(),
            speech_segments_secs: Vec::new(),
            leading_silence_secs: 0.0,
            trailing_silence_secs: 0.0,
        }
    }
}

/// Chunking thresholds the benchmark ran with.
#[derive(Clone, Debug, Serialize)]
pub struct ProfileBench {
    pub target_secs: f64,
    pub max_chunk_secs: f64,
    pub min_chunk_secs: f64,
    pub pause_secs: f64,
    pub hard_cut_lookback_secs: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct LiveBenchReport {
    pub audio_secs: f64,
    pub profile: ProfileBench,
    pub audio: AudioStats,
    pub vad: VadStats,
    pub chunks: Vec<ChunkBench>,
    /// Wall-clock seconds spent decoding all chunks.
    pub total_decode_secs: f64,
    /// Longest the decoder was behind the audio clock while recording.
    pub max_backlog_secs: f64,
    /// Longest a chunk's text was stale after it was cut, while recording.
    pub max_stale_secs: f64,
    /// Simulated seconds between you stopping and the final text being ready.
    pub finish_after_release_secs: f64,
    pub text: String,
    pub overlap_prev_secs: f64,
    pub overlap_next_secs: f64,
    pub stitch: StitchSummary,
    /// Per-chunk transcripts (only filled when requested by the corpus runner).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chunk_texts: Vec<String>,
}

impl TranscriptionManager {
    /// Feeds `audio` through the live chunked path (the live chunking profile
    /// unless `profile` overrides it) as fast as the decoder consumes it, and
    /// reports the timings a real-time session would have seen.
    pub fn bench_live_chunked(
        &self,
        audio: &[f32],
        model_id: &str,
        profile: ChunkProfile,
    ) -> Result<LiveBenchReport> {
        self.bench_live_chunked_overlap(
            audio,
            model_id,
            profile,
            OverlapSpec::default(),
            true,
            false,
        )
    }

    /// [`bench_live_chunked`](Self::bench_live_chunked) with overlap context
    /// around every cut. `include_stats` computes the (separate) full-clip VAD
    /// and level stats; the corpus runner skips them to avoid scoring the clip
    /// twice. `keep_chunk_texts` records each chunk's transcript in the report.
    pub fn bench_live_chunked_overlap(
        &self,
        audio: &[f32],
        model_id: &str,
        profile: ChunkProfile,
        overlap: OverlapSpec,
        include_stats: bool,
        keep_chunk_texts: bool,
    ) -> Result<LiveBenchReport> {
        let Some(info) = self.engine.loaded() else {
            anyhow::bail!("Model is not loaded for transcription.");
        };
        let settings = get_settings(&self.app_handle);
        let backend = settings.vad_backend;
        let plan = self.language_plan(&settings, model_id, &info);
        let thresholds = chunking::thresholds(profile);
        let mark = self.engine.cancel_mark();

        let audio_stats = if include_stats {
            audio_stats(audio)
        } else {
            AudioStats {
                peak_dbfs: 0.0,
                rms_dbfs: 0.0,
                floor_dbfs: 0.0,
            }
        };
        let vad = if include_stats {
            vad_stats(audio, backend, &self.app_handle, thresholds.vad_threshold)?
        } else {
            VadStats::skipped(backend)
        };

        // Phase 1: feed the clip the way the recorder feeds the live worker and
        // note the audio clock time at which each chunk was handed over.
        let mut chunker = Chunker::with_profile(
            {
                let app_handle = self.app_handle.clone();
                Box::new(move || create_detector(backend, &app_handle))
            },
            profile,
        );
        let mut emitted: Vec<(usize, f64)> = Vec::new();
        for frame in audio.chunks(FEED_FRAME) {
            for chunk in chunker.push(frame) {
                emitted.push((chunk.len(), chunker.samples() as f64 / RATE));
            }
        }
        let release_secs = chunker.samples() as f64 / RATE;
        for chunk in chunker.finish() {
            emitted.push((chunk.len(), release_secs));
        }

        // Chunk spans are contiguous from sample 0 (the chunker may drop a
        // speechless trailing tail, which is not a chunk).
        let mut spans: Vec<(usize, usize)> = Vec::with_capacity(emitted.len());
        let mut emitted_at: Vec<f64> = Vec::with_capacity(emitted.len());
        let mut cum = 0usize;
        for (len, at) in &emitted {
            spans.push((cum, cum + *len));
            emitted_at.push(*at);
            cum += *len;
        }
        let prev_overlap = (overlap.prev_secs.max(0.0) * RATE).round() as usize;
        let next_overlap = (overlap.next_secs.max(0.0) * RATE).round() as usize;
        let inputs = overlap_inputs(
            &spans,
            audio.len(),
            prev_overlap,
            next_overlap,
            release_secs,
            &emitted_at,
        );

        // Phase 2: decode the chunks in order, measuring each run on the wall
        // clock and placing it on the simulated real-time timeline.
        let pending = Some(PendingSetup {
            plan,
            info: info.clone(),
            settings: settings.clone(),
        });
        let mut setup: Option<RunSetup> = None;
        let mut transcripts: Vec<Transcript> = Vec::new();
        let mut chunks = Vec::with_capacity(inputs.len());
        let mut machine_free = 0.0f64;
        let mut total_decode = 0.0f64;
        let mut max_backlog = 0.0f64;
        let mut max_stale = 0.0f64;

        for (i, input) in inputs.iter().enumerate() {
            let index = i as u32 + 1;
            let (start_secs, end_secs) = spans[i];
            let start_secs = start_secs as f64 / RATE;
            let end_secs = end_secs as f64 / RATE;
            let input_audio: Vec<f32> = audio[input.start..input.end].to_vec();
            let audio_secs = input_audio.len() as f64 / RATE;
            let emitted_at_secs = emitted_at[i];
            if setup.is_none() {
                let p = pending.as_ref().expect("pending setup is resolved once");
                setup = Some(self.setup_for(&p.info, &p.settings, &p.plan, &input_audio));
            }
            let run_options: RunOptions = setup
                .as_ref()
                .expect("setup resolved above")
                .run_options
                .clone();
            let started = Instant::now();
            let transcript = self
                .run_batch(mark, input_audio, &run_options, model_id)
                .map_err(|e| anyhow::anyhow!("chunk {index} failed: {e}"))?;
            let decode_secs = started.elapsed().as_secs_f64();
            let decode_started_at = machine_free.max(input.ready_at);
            let done_at = decode_started_at + decode_secs;
            machine_free = done_at;
            total_decode += decode_secs;
            max_backlog = max_backlog.max(decode_started_at - input.ready_at);
            max_stale = max_stale.max(done_at - emitted_at_secs);
            let chars = transcript.text.chars().count();
            transcripts.push(transcript);
            chunks.push(ChunkBench {
                index,
                start_secs,
                end_secs,
                emitted_at_secs,
                decode_started_at_secs: decode_started_at,
                decode_ms: (decode_secs * 1000.0).round() as u64,
                realtime_factor: audio_secs / decode_secs.max(1e-6),
                done_at_secs: done_at,
                chars,
                input_start_secs: input.start as f64 / RATE,
                input_end_secs: input.end as f64 / RATE,
                ready_at_secs: input.ready_at,
                deduped_units: 0,
            });
        }

        let chunk_texts: Vec<String> = if keep_chunk_texts {
            transcripts.iter().map(|t| t.text.clone()).collect()
        } else {
            Vec::new()
        };
        let (text, deduped, stitch) = if prev_overlap == 0 && next_overlap == 0 {
            let (text, _) = super::join_chunks(transcripts);
            (text, vec![0usize; chunks.len()], StitchSummary::default())
        } else {
            stitch_transcripts(&transcripts, &spans, &inputs)
        };
        for (chunk, units) in chunks.iter_mut().zip(&deduped) {
            chunk.deduped_units = *units;
        }

        Ok(LiveBenchReport {
            audio_secs: audio.len() as f64 / RATE,
            profile: ProfileBench {
                target_secs: thresholds.target_secs,
                max_chunk_secs: thresholds.max_chunk_secs,
                min_chunk_secs: thresholds.min_chunk_secs,
                pause_secs: thresholds.pause_secs,
                hard_cut_lookback_secs: profile.hard_cut_lookback as f64 / RATE,
            },
            audio: audio_stats,
            vad,
            chunks,
            total_decode_secs: total_decode,
            max_backlog_secs: max_backlog,
            max_stale_secs: max_stale,
            finish_after_release_secs: (machine_free - release_secs).max(0.0),
            text,
            overlap_prev_secs: overlap.prev_secs,
            overlap_next_secs: overlap.next_secs,
            stitch,
            chunk_texts,
        })
    }
}

/// One chunk's decode input and when it is ready, in samples / simulated
/// seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OverlapInput {
    start: usize,
    end: usize,
    /// Audio clock time (clamped to the release) at which `end` has been
    /// recorded, or the cut time if that is later: the earliest this input can
    /// be decoded.
    ready_at: f64,
    /// Seconds shared with the previous chunk's input.
    overlap_secs: f64,
}

/// Decode inputs for contiguous chunk `spans` with `prev`/`next` overlap
/// samples. Next-chunk lookahead only reaches into the next chunk (never into
/// a dropped trailing tail), and delays that chunk's decode until the
/// lookahead audio exists.
fn overlap_inputs(
    spans: &[(usize, usize)],
    audio_len: usize,
    prev: usize,
    next: usize,
    release_secs: f64,
    emitted_at: &[f64],
) -> Vec<OverlapInput> {
    let n = spans.len();
    let mut out: Vec<OverlapInput> = Vec::with_capacity(n);
    for i in 0..n {
        let (start, end) = spans[i];
        let input_start = start.saturating_sub(prev);
        let next_extra = if i + 1 < n {
            next.min(spans[i + 1].1.saturating_sub(end))
        } else {
            0
        };
        let input_end = (end + next_extra).min(audio_len);
        let ready_at = if input_end > end {
            emitted_at[i].max((input_end as f64 / RATE).min(release_secs))
        } else {
            emitted_at[i]
        };
        let overlap_secs = if i == 0 {
            0.0
        } else {
            let prev_input = out[i - 1];
            let ov_start = prev_input.start.max(input_start);
            let ov_end = prev_input.end.min(input_end);
            ov_end.saturating_sub(ov_start) as f64 / RATE
        };
        out.push(OverlapInput {
            start: input_start,
            end: input_end,
            ready_at,
            overlap_secs,
        });
    }
    out
}

/// One merge unit of a transcript: a word for spaced scripts, a character for
/// unspaced ones (CJK etc.), with trailing punctuation attached.
#[derive(Clone, Debug, PartialEq)]
struct Unit {
    raw: String,
    /// Lowercased alphanumeric content used for matching; empty for a
    /// punctuation-only unit.
    norm: String,
    /// Starts with an unspaced-script character.
    unspaced: bool,
}

/// Scripts written without spaces between words (the same set
/// `chunking::join_transcripts` knows, plus their punctuation ranges).
fn is_unspaced_char(c: char) -> bool {
    matches!(
        c as u32,
        0x0E00..=0x0E7F // Thai
            | 0x0E80..=0x0EFF // Lao
            | 0x1000..=0x109F // Myanmar
            | 0x1780..=0x17FF // Khmer
            | 0x3000..=0x303F // CJK symbols and punctuation
            | 0x3040..=0x30FF // Hiragana, Katakana
            | 0x3100..=0x312F // Bopomofo
            | 0x31A0..=0x31BF // Bopomofo extended
            | 0x3400..=0x4DBF // CJK unified ideographs extension A
            | 0x4E00..=0x9FFF // CJK unified ideographs
            | 0xF900..=0xFAFF // CJK compatibility ideographs
            | 0xFF00..=0xFFEF // Halfwidth and fullwidth forms
            | 0x20000..=0x2FA1F // CJK extensions B-F, compatibility supplement
    )
}

fn tokenize(text: &str) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, units: &mut Vec<Unit>| {
        if buf.is_empty() {
            return;
        }
        let raw = std::mem::take(buf);
        let norm: String = raw
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect();
        let unspaced = raw.chars().next().is_some_and(is_unspaced_char);
        units.push(Unit {
            raw,
            norm,
            unspaced,
        });
    };
    for c in text.chars() {
        if c.is_whitespace() {
            flush(&mut buf, &mut units);
        } else if is_unspaced_char(c) && c.is_alphanumeric() {
            // Each unspaced-script character is its own unit; punctuation that
            // follows stays attached to it.
            flush(&mut buf, &mut units);
            buf.push(c);
        } else {
            buf.push(c);
        }
    }
    flush(&mut buf, &mut units);
    units
}

fn word_unit(text: &str) -> Unit {
    let raw = text.trim().to_string();
    let norm: String = raw
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    let unspaced = raw.chars().next().is_some_and(is_unspaced_char);
    Unit {
        raw,
        norm,
        unspaced,
    }
}

fn join_units(units: &[Unit]) -> String {
    let mut out = String::new();
    let mut prev_unspaced = false;
    for (i, u) in units.iter().enumerate() {
        if i > 0 && !prev_unspaced && !u.unspaced {
            out.push(' ');
        }
        out.push_str(&u.raw);
        prev_unspaced = u.unspaced;
    }
    out
}

fn join_texts(texts: &[String]) -> String {
    let mut out = String::new();
    let mut last: Option<char> = None;
    for text in texts {
        let text = text.trim();
        let Some(first) = text.chars().next() else {
            continue;
        };
        if last.is_some_and(|last| !is_unspaced_char(last) && !is_unspaced_char(first)) {
            out.push(' ');
        }
        out.push_str(text);
        last = text.chars().last();
    }
    out
}

/// Joins overlapped chunk transcripts. When the model reports word times
/// (Cohere Transcribe 2 does), every word is assigned to the chunk whose core
/// span `[start, end)` holds its midpoint: each word is emitted once, from
/// the decode that had overlap context around it, and nothing depends on the
/// two decodes agreeing on the overlapped text. Falls back to text
/// suffix/prefix dedupe when word times are missing.
fn stitch_transcripts(
    transcripts: &[Transcript],
    spans: &[(usize, usize)],
    inputs: &[OverlapInput],
) -> (String, Vec<usize>, StitchSummary) {
    let n = transcripts.len();
    if n == 0 {
        return (String::new(), Vec::new(), StitchSummary::default());
    }
    // A chunk with no speech can come back with no text and no words; that is
    // fine for word-time assignment. Only a non-empty chunk missing its word
    // times forces the text fallback.
    if transcripts
        .iter()
        .all(|t| !t.words.is_empty() || t.text.trim().is_empty())
    {
        let mut deduped = vec![0usize; n];
        let mut texts: Vec<String> = Vec::with_capacity(n);
        let mut summary = StitchSummary {
            mode: "timestamps".to_string(),
            boundaries: n.saturating_sub(1),
            matched_boundaries: n.saturating_sub(1),
            ..Default::default()
        };
        for (i, transcript) in transcripts.iter().enumerate() {
            let (core_start, core_end) = spans[i];
            let input_start = inputs[i].start as i64;
            let mut kept: Vec<Unit> = Vec::new();
            let mut dropped = 0usize;
            for word in &transcript.words {
                let abs0 = input_start + word.t0_ms.max(0) * 16;
                let abs1 = input_start + word.t1_ms.max(0) * 16;
                let mid = (abs0 + abs1) / 2;
                let keep = mid >= core_start as i64 && (mid < core_end as i64 || i + 1 == n);
                if keep {
                    kept.push(word_unit(&word.text));
                } else {
                    dropped += 1;
                }
            }
            summary.words_kept += kept.len();
            summary.words_dropped += dropped;
            deduped[i] = dropped;
            texts.push(join_units(&kept));
        }
        return (join_texts(&texts), deduped, summary);
    }
    let texts: Vec<&str> = transcripts.iter().map(|t| t.text.as_str()).collect();
    let overlaps: Vec<f64> = inputs.iter().map(|input| input.overlap_secs).collect();
    let (text, deduped, mut summary) = stitch_texts(&texts, &overlaps);
    summary.mode = "text".to_string();
    (text, deduped, summary)
}

/// Joins chunk transcripts, removing the duplicated text of overlapped audio:
/// the longest suffix of the text so far that matches the next chunk's prefix
/// (bounded by what the overlapped seconds could hold) is dropped from the
/// later chunk. Returns the merged text, the units dropped from each chunk,
/// and match statistics.
fn stitch_texts(texts: &[&str], overlaps_secs: &[f64]) -> (String, Vec<usize>, StitchSummary) {
    let mut summary = StitchSummary::default();
    let mut deduped = vec![0usize; texts.len()];
    let mut acc: Vec<Unit> = Vec::new();
    for (i, text) in texts.iter().enumerate() {
        let units = tokenize(text);
        if i == 0 {
            acc.extend(units);
            continue;
        }
        let ov = overlaps_secs.get(i).copied().unwrap_or(0.0);
        summary.boundaries += 1;
        // Rough upper bound of what the overlapped audio holds: speech is
        // rarely over ~8 units/s even for character-level scripts.
        let expected = (ov.max(0.0) * 8.0).ceil() as usize;
        summary.expected_units += expected;
        let prev_norm: Vec<&str> = acc
            .iter()
            .filter(|u| !u.norm.is_empty())
            .map(|u| u.norm.as_str())
            .collect();
        let cur_norm: Vec<&str> = units
            .iter()
            .filter(|u| !u.norm.is_empty())
            .map(|u| u.norm.as_str())
            .collect();
        let cap = expected.max(1) + 4;
        let max_k = prev_norm.len().min(cur_norm.len()).min(cap);
        let mut k = 0usize;
        if ov > 0.05 {
            for cand in (1..=max_k).rev() {
                if prev_norm[prev_norm.len() - cand..] == cur_norm[..cand] {
                    k = cand;
                    break;
                }
            }
        }
        if k > 0 {
            summary.matched_boundaries += 1;
            summary.matched_units += k;
        } else if ov > 0.05 {
            summary.unmatched_boundaries += 1;
        }
        let drop_units = if k == 0 {
            0
        } else {
            let mut seen = 0usize;
            let mut idx = units.len();
            for (ui, u) in units.iter().enumerate() {
                if u.norm.is_empty() {
                    continue;
                }
                if seen == k {
                    idx = ui;
                    break;
                }
                seen += 1;
            }
            idx
        };
        deduped[i] = drop_units;
        acc.extend(units.into_iter().skip(drop_units));
    }
    let mut out = String::new();
    let mut prev_unspaced = false;
    for (i, u) in acc.iter().enumerate() {
        if i > 0 && !prev_unspaced && !u.unspaced {
            out.push(' ');
        }
        out.push_str(&u.raw);
        prev_unspaced = u.unspaced;
    }
    (out, deduped, summary)
}

fn dbfs(value: f64) -> f64 {
    20.0 * value.max(1e-9).log10()
}

fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let energy: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (energy / samples.len() as f64).sqrt()
}

fn audio_stats(audio: &[f32]) -> AudioStats {
    let peak = audio.iter().fold(0f32, |max, &s| max.max(s.abs())) as f64;
    // 50 ms windows; the quietest tenth's RMS stands in for the noise floor.
    let mut windows: Vec<f64> = audio.chunks(800).map(rms).collect();
    windows.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let floor = windows.get(windows.len() / 10).copied().unwrap_or(0.0);
    AudioStats {
        peak_dbfs: dbfs(peak),
        rms_dbfs: dbfs(rms(audio)),
        floor_dbfs: dbfs(floor),
    }
}

fn vad_stats(
    audio: &[f32],
    backend: VadBackend,
    app: &tauri::AppHandle,
    threshold: f32,
) -> Result<VadStats> {
    let mut scorer = create_detector(backend, app)?;
    let frame = scorer.frame_samples();
    let whole = audio.len() / frame * frame;
    let mut probs = if whole > 0 {
        scorer.score(&audio[..whole])?
    } else {
        Vec::new()
    };
    if audio.len() > whole {
        let mut tail = audio[whole..].to_vec();
        tail.resize(frame, 0.0);
        probs.extend(scorer.score(&tail)?);
    }
    let frame_secs = frame as f64 / RATE;
    let speech_frames = probs.iter().filter(|&&p| p >= threshold).count();
    let mut sorted = probs.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let at = |q: f64| -> f64 {
        if sorted.is_empty() {
            0.0
        } else {
            sorted[((sorted.len() - 1) as f64 * q).round() as usize] as f64
        }
    };
    let segments = chunking::speech_segments(&probs, frame, audio.len());
    let pauses_secs: Vec<f64> = segments
        .windows(2)
        .map(|pair| (pair[1].start - pair[0].end) as f64 / RATE)
        .collect();
    let speech_segments_secs: Vec<f64> = segments
        .iter()
        .map(|segment| (segment.end - segment.start) as f64 / RATE)
        .collect();
    let leading_silence_secs = segments
        .first()
        .map(|segment| segment.start as f64 / RATE)
        .unwrap_or(audio.len() as f64 / RATE);
    let trailing_silence_secs = segments
        .last()
        .map(|segment| audio.len().saturating_sub(segment.end) as f64 / RATE)
        .unwrap_or(audio.len() as f64 / RATE);
    Ok(VadStats {
        backend: match backend {
            VadBackend::Silero => "silero".to_string(),
            VadBackend::Earshot => "earshot".to_string(),
        },
        frame_ms: frame_secs * 1000.0,
        frames: probs.len(),
        speech_secs: speech_frames as f64 * frame_secs,
        silence_secs: (probs.len() - speech_frames) as f64 * frame_secs,
        prob_mean: if probs.is_empty() {
            0.0
        } else {
            probs.iter().map(|&p| p as f64).sum::<f64>() / probs.len() as f64
        },
        prob_p10: at(0.10),
        prob_p50: at(0.50),
        prob_p90: at(0.90),
        pauses_secs,
        speech_segments_secs,
        leading_silence_secs,
        trailing_silence_secs,
    })
}

/// Parses `target,max,min[,pause[,lookback]]` seconds into a chunking profile.
/// Optional `pause` defaults to the profile's pause, optional `lookback` (the
/// hard-cut pause/quiet-snap window before `max`; `0` cuts at exact `max`) to
/// the profile's hard-cut lookback.
pub fn parse_chunk_profile(spec: &str) -> Result<ChunkProfile> {
    let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
    if !(3..=5).contains(&parts.len()) {
        anyhow::bail!(
            "expected TARGET,MAX,MIN[,PAUSE[,LOOKBACK]] seconds, e.g. 12,25,2.5,1.5 (got '{spec}')"
        );
    }
    let mut secs = [0f64; 5];
    for (slot, part) in secs.iter_mut().zip(&parts) {
        *slot = part
            .parse::<f64>()
            .map_err(|_| anyhow::anyhow!("not a number of seconds: '{part}'"))?;
    }
    let [target, max_chunk, min_chunk, pause, lookback] = secs;
    if !(min_chunk > 0.0 && target >= min_chunk && max_chunk >= target) {
        anyhow::bail!("need 0 < MIN <= TARGET <= MAX (got {spec})");
    }
    if parts.len() >= 4 && (pause <= 0.0 || pause.is_nan()) {
        anyhow::bail!("PAUSE must be a positive number of seconds (got {spec})");
    }
    if parts.len() == 5 && (lookback < 0.0 || lookback.is_nan()) {
        anyhow::bail!("LOOKBACK must be >= 0 seconds (got {spec})");
    }
    let mut profile = ChunkProfile::from_secs(target, max_chunk, min_chunk);
    if parts.len() >= 4 {
        profile = profile.with_pause(pause);
    }
    if parts.len() == 5 {
        profile = profile.with_hard_cut_lookback(lookback);
    }
    Ok(profile)
}

/// Prints the report for the headless `--bench-live` path.
pub fn print_report(report: &LiveBenchReport) {
    println!(
        "audio={:.2}s profile=target {:.1}s / max {:.1}s / min {:.1}s",
        report.audio_secs,
        report.profile.target_secs,
        report.profile.max_chunk_secs,
        report.profile.min_chunk_secs,
    );
    println!(
        "levels: peak={:.1}dBFS rms={:.1}dBFS noise_floor={:.1}dBFS",
        report.audio.peak_dbfs, report.audio.rms_dbfs, report.audio.floor_dbfs
    );
    let vad = &report.vad;
    let mut pauses = vad.pauses_secs.clone();
    pauses.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pause_median = pauses.get(pauses.len() / 2).copied().unwrap_or(0.0);
    let pause_max = pauses.last().copied().unwrap_or(0.0);
    println!(
        "vad: backend={} frame={:.0}ms speech={:.1}s ({:.0}%) silence={:.1}s pauses={} (median {:.2}s, max {:.2}s) prob mean={:.2} p10={:.2} p50={:.2} p90={:.2}",
        vad.backend,
        vad.frame_ms,
        vad.speech_secs,
        100.0 * vad.speech_secs / report.audio_secs.max(1e-9),
        vad.silence_secs,
        pauses.len(),
        pause_median,
        pause_max,
        vad.prob_mean,
        vad.prob_p10,
        vad.prob_p50,
        vad.prob_p90,
    );
    println!("chunks: {}", report.chunks.len());
    println!("  #   start     end     dur   emitted  started  decode     rtf   done@  chars");
    for c in &report.chunks {
        println!(
            "  {:>2}  {:>6.2}s {:>6.2}s {:>5.1}s  {:>6.2}s  {:>6.2}s  {:>5.2}s  {:>5.1}x  {:>6.2}s  {}",
            c.index,
            c.start_secs,
            c.end_secs,
            c.end_secs - c.start_secs,
            c.emitted_at_secs,
            c.decode_started_at_secs,
            c.decode_ms as f64 / 1000.0,
            c.realtime_factor,
            c.done_at_secs,
            c.chars,
        );
    }
    println!(
        "summary: decode_total={:.2}s max_backlog={:.2}s max_stale={:.2}s finish_after_release={:.2}s",
        report.total_decode_secs,
        report.max_backlog_secs,
        report.max_stale_secs,
        report.finish_after_release_secs,
    );
    if report.overlap_prev_secs > 0.0 || report.overlap_next_secs > 0.0 {
        println!(
            "overlap: prev={:.2}s next={:.2}s stitch={} words kept={} dropped={} boundaries={} matched={} unmatched={} units={}",
            report.overlap_prev_secs,
            report.overlap_next_secs,
            report.stitch.mode,
            report.stitch.words_kept,
            report.stitch.words_dropped,
            report.stitch.boundaries,
            report.stitch.matched_boundaries,
            report.stitch.unmatched_boundaries,
            report.stitch.matched_units,
        );
    }
    println!("text: {}", report.text);
}

/// One config in a `--bench-corpus` matrix. `kind` is `reference` (whole-clip
/// batch decode, the accuracy baseline) or `live` (simulated live chunking
/// with an optional overlap).
#[derive(Clone, Debug, Deserialize)]
pub struct CorpusConfig {
    pub name: String,
    #[serde(default = "default_corpus_kind")]
    pub kind: String,
    #[serde(default)]
    pub target: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub pause: Option<f64>,
    #[serde(default)]
    pub lookback: Option<f64>,
    #[serde(default)]
    pub soft_max: Option<f64>,
    #[serde(default)]
    pub overlap_prev: f64,
    #[serde(default)]
    pub overlap_next: f64,
}

fn default_corpus_kind() -> String {
    "live".to_string()
}

#[derive(Clone, Debug, Deserialize)]
pub struct CorpusMatrix {
    pub configs: Vec<CorpusConfig>,
}

fn corpus_profile(config: &CorpusConfig) -> Result<ChunkProfile> {
    let target = config.target.unwrap_or(12.0);
    let max = config.max.unwrap_or(25.0);
    let min = config.min.unwrap_or(2.5);
    let pause = config.pause.unwrap_or(1.0);
    let lookback = config.lookback.unwrap_or(3.0);
    if !(min > 0.0 && target >= min && max >= target) {
        anyhow::bail!(
            "config '{}': need 0 < MIN <= TARGET <= MAX (got {}/{}/{})",
            config.name,
            min,
            target,
            max
        );
    }
    if pause <= 0.0 || pause.is_nan() {
        anyhow::bail!("config '{}': PAUSE must be positive", config.name);
    }
    if lookback < 0.0 || lookback.is_nan() {
        anyhow::bail!("config '{}': LOOKBACK must be >= 0", config.name);
    }
    let mut profile = ChunkProfile::from_secs(target, max, min)
        .with_pause(pause)
        .with_hard_cut_lookback(lookback);
    if let Some(soft) = config.soft_max {
        profile = profile.with_soft_max(soft);
    }
    Ok(profile)
}

fn wav_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| anyhow!("cannot read directory {}: {}", dir.display(), e))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        })
        .collect();
    files.sort();
    Ok(files)
}

fn corpus_key(file: &str, kind: &str, config: &str) -> String {
    format!("{file}\t{kind}\t{config}")
}

fn load_done_keys(path: &Path) -> HashSet<String> {
    let mut done = HashSet::new();
    let Ok(file) = std::fs::File::open(path) else {
        return done;
    };
    for line in BufReader::new(file).lines().map_while(|line| line.ok()) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let Some(file) = value.get("file").and_then(|v| v.as_str()) else {
            continue;
        };
        let kind = value.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let config = value.get("config").and_then(|v| v.as_str()).unwrap_or("");
        done.insert(corpus_key(file, kind, config));
    }
    done
}

fn corpus_row(
    kind: &str,
    file: &str,
    config: &str,
    mut value: serde_json::Value,
) -> serde_json::Value {
    if let Some(obj) = value.as_object_mut() {
        obj.insert("kind".to_string(), serde_json::json!(kind));
        obj.insert("file".to_string(), serde_json::json!(file));
        if !config.is_empty() {
            obj.insert("config".to_string(), serde_json::json!(config));
        }
    }
    value
}

/// Headless corpus runner behind `--bench-corpus`: loads the model once and
/// appends one JSON row per (file, config) to `--bench-out`. Rows already in
/// the output file are skipped, so an interrupted run resumes where it stopped.
pub fn run_corpus(app: &AppHandle, tm: &TranscriptionManager, args: &CliArgs) -> i32 {
    match run_corpus_inner(app, tm, args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: --bench-corpus failed: {:#}", e);
            1
        }
    }
}

fn run_corpus_inner(app: &AppHandle, tm: &TranscriptionManager, args: &CliArgs) -> Result<()> {
    let dir = args
        .bench_corpus
        .as_ref()
        .ok_or_else(|| anyhow!("--bench-corpus needs a directory"))?;
    let out_path = args
        .bench_out
        .as_ref()
        .ok_or_else(|| anyhow!("--bench-corpus needs --bench-out JSONL"))?;
    let min_secs = args.bench_min_secs;
    let settings = get_settings(app);
    let files = wav_files(dir)?;
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let done = load_done_keys(out_path);
    let mut out = std::io::BufWriter::new(
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(out_path)
            .map_err(|e| anyhow!("cannot open {}: {}", out_path.display(), e))?,
    );

    if args.bench_vad_only {
        let threshold = chunking::thresholds(ChunkProfile::LIVE).vad_threshold;
        for path in &files {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            if done.contains(&corpus_key(&name, "vad", "")) {
                continue;
            }
            let samples = read_wav_samples(path)?;
            let audio_secs = samples.len() as f64 / RATE;
            if audio_secs < min_secs {
                continue;
            }
            let vad = vad_stats(&samples, settings.vad_backend, app, threshold)?;
            let row = corpus_row(
                "vad",
                &name,
                "",
                serde_json::json!({
                    "audio_secs": audio_secs,
                    "vad": vad,
                }),
            );
            writeln!(out, "{}", serde_json::to_string(&row)?)?;
            out.flush()?;
            eprintln!(
                "vad {name} {:.1}s pauses={} speech_segments={}",
                audio_secs,
                row.pointer("/vad/pauses_secs")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0),
                row.pointer("/vad/speech_segments_secs")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0),
            );
        }
        return Ok(());
    }

    let matrix_path = args
        .bench_configs
        .as_ref()
        .ok_or_else(|| anyhow!("--bench-corpus needs --bench-configs JSON"))?;
    let matrix: CorpusMatrix = serde_json::from_str(
        &std::fs::read_to_string(matrix_path)
            .map_err(|e| anyhow!("cannot read {}: {}", matrix_path.display(), e))?,
    )
    .map_err(|e| anyhow!("bad matrix {}: {}", matrix_path.display(), e))?;
    let mut profiles = Vec::with_capacity(matrix.configs.len());
    for config in &matrix.configs {
        let profile = if config.kind == "live" {
            Some(corpus_profile(config)?)
        } else {
            None
        };
        profiles.push(profile);
    }

    let model_id = args
        .model
        .clone()
        .unwrap_or_else(|| settings.selected_model.clone());
    if model_id.is_empty() {
        anyhow::bail!("no model selected (pass --model or pick one in the app)");
    }
    let load_start = Instant::now();
    tm.load_model_with_device(&model_id, args.device_index)
        .map_err(|e| anyhow!("load_model('{}') failed: {}", model_id, e))?;
    eprintln!(
        "loaded {} in {} ms",
        model_id,
        load_start.elapsed().as_millis()
    );

    let mut done = done;
    for path in &files {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        let missing: Vec<usize> = matrix
            .configs
            .iter()
            .enumerate()
            .filter(|(_, config)| {
                let kind = config.kind.as_str();
                let key = corpus_key(&name, kind, if kind == "live" { &config.name } else { "" });
                !done.contains(&key)
            })
            .map(|(i, _)| i)
            .collect();
        if missing.is_empty() {
            continue;
        }
        let samples = read_wav_samples(path)?;
        let audio_secs = samples.len() as f64 / RATE;
        if audio_secs < min_secs {
            continue;
        }
        for i in missing {
            let config = &matrix.configs[i];
            let started = Instant::now();
            match config.kind.as_str() {
                "reference" => {
                    let text = tm
                        .transcribe(samples.clone())
                        .map_err(|e| anyhow!("{name}: reference failed: {:#}", e))?;
                    let run_ms = started.elapsed().as_millis() as u64;
                    let row = corpus_row(
                        "reference",
                        &name,
                        "",
                        serde_json::json!({
                            "audio_secs": audio_secs,
                            "run_ms": run_ms,
                            "text": text,
                        }),
                    );
                    writeln!(out, "{}", serde_json::to_string(&row)?)?;
                    out.flush()?;
                    eprintln!("{name} reference {:.2}s", run_ms as f64 / 1000.0);
                    done.insert(corpus_key(&name, "reference", ""));
                }
                "live" => {
                    let profile = profiles[i].expect("live profiles were built above");
                    let overlap = OverlapSpec {
                        prev_secs: config.overlap_prev,
                        next_secs: config.overlap_next,
                    };
                    let report = tm
                        .bench_live_chunked_overlap(
                            &samples,
                            &model_id,
                            profile,
                            overlap,
                            false,
                            args.bench_chunk_texts,
                        )
                        .map_err(|e| anyhow!("{name}: config '{}' failed: {:#}", config.name, e))?;
                    let run_ms = started.elapsed().as_millis() as u64;
                    let value = serde_json::to_value(&report)?;
                    let row = corpus_row("live", &name, &config.name, value);
                    let mut row = row;
                    if let Some(obj) = row.as_object_mut() {
                        obj.insert("run_ms".to_string(), serde_json::json!(run_ms));
                    }
                    writeln!(out, "{}", serde_json::to_string(&row)?)?;
                    out.flush()?;
                    eprintln!(
                        "{name} {} {:.2}s chunks={} finish={:.2}s",
                        config.name,
                        run_ms as f64 / 1000.0,
                        report.chunks.len(),
                        report.finish_after_release_secs
                    );
                    done.insert(corpus_key(&name, "live", &config.name));
                }
                other => anyhow::bail!("config '{}': unknown kind '{other}'", config.name),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{overlap_inputs, parse_chunk_profile, stitch_texts, tokenize, OverlapInput};

    const RATE: f64 = 16_000.0;

    #[test]
    fn overlap_inputs_extend_and_delay_by_lookahead() {
        // 0.5 s, 1.0 s and 1.0 s contiguous chunks; 0.5 s prev and next overlap.
        let spans = [(0usize, 8000usize), (8000, 24000), (24000, 40000)];
        let emitted = [0.5, 1.5, 2.5];
        let inputs = overlap_inputs(&spans, 40000, 8000, 8000, 2.5, &emitted);
        // First chunk: no prev audio, 0.5 s lookahead into chunk 2; its decode
        // waits until 1.0 s of audio is recorded.
        assert_eq!(
            inputs[0],
            OverlapInput {
                start: 0,
                end: 16000,
                ready_at: 1.0,
                overlap_secs: 0.0
            }
        );
        // Middle chunk: 0.5 s before its cut and 0.5 s after; ready at 2.0 s.
        assert_eq!(
            inputs[1],
            OverlapInput {
                start: 0,
                end: 32000,
                ready_at: 2.0,
                overlap_secs: 1.0
            }
        );
        // Last chunk: 0.5 s prev overlap, no lookahead; overlaps 1.0 s with the
        // middle chunk's input.
        assert_eq!(
            inputs[2],
            OverlapInput {
                start: 16000,
                end: 40000,
                ready_at: 2.5,
                overlap_secs: 1.0
            }
        );
        // No overlap: every input is exactly its chunk, ready at its cut.
        let plain = overlap_inputs(&spans, 40000, 0, 0, 2.5, &emitted);
        for (i, input) in plain.iter().enumerate() {
            assert_eq!((input.start, input.end), spans[i]);
            assert_eq!(input.ready_at, emitted[i]);
            assert_eq!(input.overlap_secs, 0.0);
        }
    }

    #[test]
    fn overlap_inputs_clamp_lookahead_to_next_chunk_and_release() {
        // A short last chunk: the first chunk's lookahead only reaches into
        // the second chunk, and the second chunk's ready time is clamped to
        // the release (lookahead never past the end).
        let spans = [(0usize, 8000usize), (8000, 10000)];
        let emitted = [0.5, 0.625];
        let inputs = overlap_inputs(&spans, 10000, 0, 16000, 0.625, &emitted);
        assert_eq!(inputs[0].end, 10000);
        assert_eq!(inputs[0].ready_at, 0.625);
        assert_eq!(inputs[1].end, 10000);
        assert_eq!(inputs[1].ready_at, 0.625);
    }

    #[test]
    fn stitch_removes_duplicated_overlap_words() {
        let texts = [
            "Hello world, this is",
            "this is a test.",
            "a test. And more",
        ];
        let overlaps = [0.0, 1.0, 0.5];
        let (text, deduped, summary) = stitch_texts(&texts, &overlaps);
        assert_eq!(text, "Hello world, this is a test. And more");
        assert_eq!(deduped, vec![0, 2, 2]);
        assert_eq!(summary.boundaries, 2);
        assert_eq!(summary.matched_boundaries, 2);
        assert_eq!(summary.unmatched_boundaries, 0);
        assert_eq!(summary.matched_units, 4);
    }

    #[test]
    fn stitch_handles_unspaced_scripts() {
        let texts = ["今天天气很好", "天气很好我们去公园吧", "公园吧。"];
        let overlaps = [0.0, 1.0, 0.5];
        let (text, deduped, summary) = stitch_texts(&texts, &overlaps);
        // The duplicated tail is dropped with its attached punctuation.
        assert_eq!(text, "今天天气很好我们去公园吧");
        assert_eq!(deduped, vec![0, 4, 3]);
        assert_eq!(summary.matched_boundaries, 2);
    }

    #[test]
    fn stitch_keeps_text_when_overlap_does_not_match() {
        let texts = ["one two three", "four five six"];
        let overlaps = [0.0, 0.5];
        let (text, deduped, summary) = stitch_texts(&texts, &overlaps);
        assert_eq!(text, "one two three four five six");
        assert_eq!(deduped, vec![0, 0]);
        assert_eq!(summary.unmatched_boundaries, 1);
        // Zero overlap never deduplicates, even with identical boundary words.
        let (text, deduped, summary) = stitch_texts(&["a b", "b c"], &[0.0, 0.0]);
        assert_eq!(text, "a b b c");
        assert_eq!(deduped, vec![0, 0]);
        assert_eq!(summary.unmatched_boundaries, 0);
    }

    #[test]
    fn tokenize_keeps_punctuation_and_scripts() {
        let units = tokenize("Hello, world! 你好，世界。");
        let raws: Vec<&str> = units.iter().map(|u| u.raw.as_str()).collect();
        assert_eq!(raws, vec!["Hello,", "world!", "你", "好，", "世", "界。"]);
        let norms: Vec<&str> = units.iter().map(|u| u.norm.as_str()).collect();
        assert_eq!(norms, vec!["hello", "world", "你", "好", "世", "界"]);
        assert!(!units[0].unspaced);
        assert!(units[2].unspaced);
    }

    #[test]
    fn chunk_profile_spec_accepts_optional_pause_and_lookback() {
        let three = parse_chunk_profile("12,25,2.5").unwrap();
        assert_eq!(three.pause as f64 / RATE, 1.0);
        assert_eq!(three.hard_cut_lookback as f64 / RATE, 3.0);

        let four = parse_chunk_profile("12,25,2.5,0.8").unwrap();
        assert_eq!(four.pause as f64 / RATE, 0.8);
        assert_eq!(four.hard_cut_lookback as f64 / RATE, 3.0);

        let five = parse_chunk_profile("6,25,2.5,1.5,0").unwrap();
        assert_eq!(five.hard_cut_lookback, 0);
        assert_eq!(five.max_chunk as f64 / RATE, 25.0);

        assert!(parse_chunk_profile("12,25,2.5,NaN").is_err());
        assert!(parse_chunk_profile("12,25,2.5,1.5,NaN").is_err());
        assert!(parse_chunk_profile("12,25,2.5,1.5,-1").is_err());
        assert!(parse_chunk_profile("2,25,6").is_err(), "min > target");
        assert!(parse_chunk_profile("12,25").is_err());
    }
}
