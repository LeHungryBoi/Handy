//! Headless benchmark of the live long-form chunked decode over a WAV clip.
//!
//! The clip is fed to the chunker frame by frame (16 ms, as the recorder
//! delivers it) as fast as the decoder consumes it — no real-time pacing —
//! and a simulated clock reports what the live path would have felt like:
//! when each chunk was cut, how long it took to decode, how far the decoder
//! fell behind the audio while recording, and how long after you stop talking
//! the final text is ready.

use std::time::Instant;

use anyhow::Result;
use serde::Serialize;
use transcribe_cpp::{RunOptions, Transcript};

use super::chunked::PendingSetup;
use super::{RunSetup, TranscriptionManager};
use crate::audio_toolkit::chunking::{self, ChunkProfile, Chunker};
use crate::managers::audio::create_detector;
use crate::settings::{get_settings, VadBackend};

const RATE: f64 = 16_000.0;
/// The recorder hands the live worker 16 ms frames (256 samples at 16 kHz).
const FEED_FRAME: usize = 256;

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
        let Some(info) = self.engine.loaded() else {
            anyhow::bail!("Model is not loaded for transcription.");
        };
        let settings = get_settings(&self.app_handle);
        let backend = settings.vad_backend;
        let plan = self.language_plan(&settings, model_id, &info);
        let thresholds = chunking::thresholds(profile);
        let mark = self.engine.cancel_mark();

        let audio_stats = audio_stats(audio);
        let vad = vad_stats(audio, backend, &self.app_handle, thresholds.vad_threshold)?;

        // Phase 1: feed the clip the way the recorder feeds the live worker and
        // note the audio clock time at which each chunk was handed over.
        let mut chunker = Chunker::with_profile(
            {
                let app_handle = self.app_handle.clone();
                Box::new(move || create_detector(backend, &app_handle))
            },
            profile,
        );
        let mut emitted: Vec<(Vec<f32>, f64)> = Vec::new();
        for frame in audio.chunks(FEED_FRAME) {
            for chunk in chunker.push(frame) {
                emitted.push((chunk, chunker.samples() as f64 / RATE));
            }
        }
        let release_secs = chunker.samples() as f64 / RATE;
        for chunk in chunker.finish() {
            emitted.push((chunk, release_secs));
        }

        // Phase 2: decode the chunks in order, measuring each run on the wall
        // clock and placing it on the simulated real-time timeline.
        let mut pending = Some(PendingSetup {
            plan,
            info: info.clone(),
            settings: settings.clone(),
        });
        let mut setup: Option<RunSetup> = None;
        let mut transcripts: Vec<Transcript> = Vec::new();
        let mut chunks = Vec::with_capacity(emitted.len());
        let mut decoded_samples = 0usize;
        let mut machine_free = 0.0f64;
        let mut total_decode = 0.0f64;
        let mut max_backlog = 0.0f64;
        let mut max_stale = 0.0f64;

        for (i, (chunk, emitted_at)) in emitted.into_iter().enumerate() {
            let index = i as u32 + 1;
            let start_secs = decoded_samples as f64 / RATE;
            let chunk_samples = chunk.len();
            let end_secs = (decoded_samples + chunk_samples) as f64 / RATE;
            let audio_secs = chunk_samples as f64 / RATE;
            if setup.is_none() {
                let p = pending.as_ref().expect("pending setup is resolved once");
                setup = Some(self.setup_for(&p.info, &p.settings, &p.plan, &chunk));
            }
            let run_options: RunOptions = setup
                .as_ref()
                .expect("setup resolved above")
                .run_options
                .clone();
            let started = Instant::now();
            let transcript = self
                .run_batch(mark, chunk, &run_options, model_id)
                .map_err(|e| anyhow::anyhow!("chunk {index} failed: {e}"))?;
            let decode_secs = started.elapsed().as_secs_f64();
            let decode_started_at = machine_free.max(emitted_at);
            let done_at = decode_started_at + decode_secs;
            machine_free = done_at;
            total_decode += decode_secs;
            max_backlog = max_backlog.max(decode_started_at - emitted_at);
            max_stale = max_stale.max(done_at - emitted_at);
            let chars = transcript.text.chars().count();
            transcripts.push(transcript);
            decoded_samples += chunk_samples;
            chunks.push(ChunkBench {
                index,
                start_secs,
                end_secs,
                emitted_at_secs: emitted_at,
                decode_started_at_secs: decode_started_at,
                decode_ms: (decode_secs * 1000.0).round() as u64,
                realtime_factor: audio_secs / decode_secs.max(1e-6),
                done_at_secs: done_at,
                chars,
            });
        }

        let (text, _) = super::join_chunks(transcripts);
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
        })
    }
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
    println!("text: {}", report.text);
}

#[cfg(test)]
mod tests {
    use super::parse_chunk_profile;

    const RATE: f64 = 16_000.0;

    #[test]
    fn chunk_profile_spec_accepts_optional_pause_and_lookback() {
        let three = parse_chunk_profile("12,25,2.5").unwrap();
        assert_eq!(three.pause as f64 / RATE, 1.5);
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
