//! Long-form chunked decoding, shared by a live recording and a batch clip:
//! both cut the same audio at the same pauses and decode it the same way.

use std::time::Instant;

use log::info;
use transcribe_cpp::Transcript;

use super::debug::DebugReporter;
use super::overlap::{core_text, OverlapAssembler, OverlapChunk, OverlapSpec};
use super::{PreviewScript, RunSetup, TranscriptionManager};
use crate::audio_toolkit::chunking::{ChunkProfile, Chunker};
use crate::engine_supervisor::{CancelMark, EngineError, LoadedInfo};
use crate::language_detection::Plan;
use crate::managers::audio::create_detector;
use crate::settings::{get_settings, AppSettings, ChineseScript, VadBackend};

/// How a chunked decode's runs are set up: known up front (a whole clip), or
/// once the first chunk's audio can pick the language (a live recording).
pub(super) enum ChunkSetup {
    Ready(Box<RunSetup>),
    Pending(Box<PendingSetup>),
}

/// What a chunked decode's setup is resolved from.
pub(super) struct PendingSetup {
    pub plan: Plan,
    pub info: LoadedInfo,
    pub settings: AppSettings,
}

impl ChunkSetup {
    /// The setup, resolving a pending one with `audio`.
    fn resolve(&mut self, tm: &TranscriptionManager, audio: &[f32]) -> &RunSetup {
        if let Self::Pending(pending) = self {
            let setup = tm.setup_for(&pending.info, &pending.settings, &pending.plan, audio);
            *self = Self::Ready(Box::new(setup));
        }
        match self {
            Self::Ready(setup) => setup,
            Self::Pending(_) => unreachable!("resolved above"),
        }
    }
}

/// How the chunker cuts and how much context each decode input carries.
pub(super) struct ChunkSettings {
    pub profile: ChunkProfile,
    pub overlap: OverlapSpec,
}

/// Where each decoded chunk sat in the recording: its own core span and the
/// wider decode input span (which includes overlap context when enabled).
pub(super) struct ChunkSpans {
    pub cores: Vec<(usize, usize)>,
    pub inputs: Vec<(usize, usize)>,
    /// True when decode inputs carried overlap context, so the final text is
    /// stitched by word times instead of joined in order.
    pub overlapped: bool,
}

/// Cuts audio at pauses as it arrives and decodes each chunk once its cut is
/// certain, so a recording has only its last chunk left when it stops.
pub(super) struct ChunkedDecode<'a> {
    tm: &'a TranscriptionManager,
    /// Every chunk's run stops with one cancel.
    mark: CancelMark,
    setup: ChunkSetup,
    model_id: String,
    chinese_script: ChineseScript,
    chunker: Chunker,
    /// Builds the decode inputs: plain chunks, or chunks widened with previous
    /// and next audio when overlap is enabled.
    overlap: OverlapAssembler,
    transcripts: Vec<Transcript>,
    spans: ChunkSpans,
    /// Chunks handled so far (successful or failed), for debug numbering.
    chunks_handled: u32,
    /// Publishes chunk state to the debug overlay; `None` for a batch clip.
    debug: Option<DebugReporter>,
    /// The first run that failed or was cancelled; nothing more is decoded
    /// after it.
    failure: Option<EngineError>,
}

impl<'a> ChunkedDecode<'a> {
    pub(super) fn new(
        tm: &'a TranscriptionManager,
        mark: CancelMark,
        setup: ChunkSetup,
        model_id: &str,
        backend: VadBackend,
        chunks: ChunkSettings,
        debug: Option<DebugReporter>,
    ) -> Self {
        // The VAD is only loaded if the audio turns out long enough to cut.
        let app_handle = tm.app_handle.clone();
        let overlap = OverlapAssembler::new(chunks.overlap);
        Self {
            tm,
            mark,
            setup,
            chinese_script: get_settings(&tm.app_handle).chinese_script,
            model_id: model_id.to_string(),
            chunker: Chunker::with_profile(
                Box::new(move || create_detector(backend, &app_handle)),
                chunks.profile,
            ),
            spans: ChunkSpans {
                cores: Vec::new(),
                inputs: Vec::new(),
                overlapped: overlap.overlapped(),
            },
            overlap,
            transcripts: Vec::new(),
            chunks_handled: 0,
            debug,
            failure: None,
        }
    }

    /// A whole clip's chunks, decoded in order, and the setup they ran with.
    pub(super) fn decode_clip(
        tm: &'a TranscriptionManager,
        mark: CancelMark,
        setup: ChunkSetup,
        audio: Vec<f32>,
        model_id: &str,
        backend: VadBackend,
    ) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        let mut decode = Self::new(
            tm,
            mark,
            setup,
            model_id,
            backend,
            ChunkSettings {
                profile: ChunkProfile::BATCH,
                overlap: OverlapSpec::default(),
            },
            None,
        );
        decode.push(audio);
        let (transcripts, setup, _) = decode.finish()?;
        Ok((transcripts, setup))
    }

    /// Samples pushed so far.
    pub(super) fn samples(&self) -> usize {
        self.chunker.samples()
    }

    /// Chunks decoded so far.
    pub(super) fn decoded(&self) -> usize {
        self.transcripts.len()
    }

    /// Whether a failure already ended the decode; [`finish`](Self::finish)
    /// reports it.
    pub(super) fn failed(&self) -> bool {
        self.failure.is_some()
    }

    /// Adds audio, decoding each chunk it makes certain (and, with next-chunk
    /// lookahead, each chunk whose lookahead audio has now been recorded).
    pub(super) fn push(&mut self, pcm: Vec<f32>) {
        if self.failure.is_some() {
            return;
        }
        self.overlap.push_audio(&pcm);
        let chunks = self.chunker.push(pcm);
        if let Some(debug) = &self.debug {
            debug.tick(&self.chunker, "recording", false);
        }
        for chunk in chunks {
            self.overlap.emit_chunk(chunk);
        }
        let ready = self.overlap.take_ready(false);
        self.decode(ready);
    }

    /// Decodes what is left. Every chunk's transcript in order, the setup
    /// they ran with, and where each chunk sat in the recording, or the run
    /// that failed or was cancelled.
    pub(super) fn finish(mut self) -> Result<(Vec<Transcript>, RunSetup, ChunkSpans), EngineError> {
        if self.failure.is_none() {
            let chunks = self.chunker.finish();
            if let Some(debug) = &self.debug {
                debug.tick(&self.chunker, "finalizing", true);
            }
            for chunk in chunks {
                self.overlap.emit_chunk(chunk);
            }
            // A dropped trailing silence is not part of any chunk, so the
            // last chunk's lookahead stops at the end of the last chunk.
            self.overlap.mark_finished();
            let ready = self.overlap.take_ready(true);
            self.decode(ready);
        }
        if let Some(debug) = &self.debug {
            debug.tick(&self.chunker, "done", true);
        }
        if let Some(failure) = self.failure {
            return Err(failure);
        }
        if self.transcripts.len() > 1 {
            info!(
                "Decoded {:.1}s of audio in {} chunks",
                self.samples() as f64 / 16_000.0,
                self.transcripts.len()
            );
        }
        // No chunk at all (no audio) still needs a setup to finish with.
        self.setup.resolve(self.tm, &[]);
        let ChunkSetup::Ready(setup) = self.setup else {
            unreachable!("resolved above")
        };
        Ok((self.transcripts, *setup, self.spans))
    }

    fn decode(&mut self, chunks: Vec<OverlapChunk>) {
        for chunk in chunks {
            if self.failure.is_some() {
                return;
            }
            // Chunks decode one at a time on this worker: while one runs, the
            // audio frames arriving behind it queue on the stream channel.
            let OverlapChunk {
                input,
                input_start,
                core_start,
                core_end,
            } = chunk;
            let input_end = input_start + input.len();
            self.chunks_handled += 1;
            let index = self.chunks_handled;
            if let Some(debug) = &self.debug {
                debug.chunk_started(
                    &self.chunker,
                    index,
                    core_start as f64 / 16_000.0,
                    core_end as f64 / 16_000.0,
                );
            }
            // The first chunk picks the language for every chunk.
            let setup = self.setup.resolve(self.tm, &input);
            let run_options = setup.run_options.clone();
            let settings = get_settings(&self.tm.app_handle);
            let preview_script =
                PreviewScript::new(self.chinese_script, &setup.output_language(&settings, None));
            let audio_secs = input.len() as f64 / 16_000.0;
            let started = Instant::now();
            match self
                .tm
                .run_batch(self.mark, input, &run_options, &self.model_id)
            {
                Ok(transcript) => {
                    // With overlap the decode heard neighbouring chunks too;
                    // the preview shows only this chunk's own span.
                    let core = if self.spans.overlapped {
                        core_text(&transcript, input_start, core_start, core_end)
                    } else {
                        transcript.text.clone()
                    };
                    let chars = core.chars().count();
                    let (preview_text, _) = preview_script.convert(&core, "");
                    self.transcripts.push(transcript);
                    self.spans.cores.push((core_start, core_end));
                    self.spans.inputs.push((input_start, input_end));
                    let elapsed = started.elapsed();
                    if let Some(debug) = &self.debug {
                        debug.chunk_done(
                            &self.chunker,
                            index,
                            elapsed,
                            audio_secs,
                            chars,
                            &preview_text,
                        );
                    }
                    // Real-time factor: audio seconds decoded per second of
                    // wall clock. Floored so a near-instant decode reports a
                    // large factor instead of infinity.
                    let elapsed_secs = elapsed.as_secs_f64().max(1e-6);
                    info!(
                        "Decoded long-form chunk {} ({:.1}s of audio) in {:.2}s ({:.0}x real time)",
                        self.transcripts.len(),
                        audio_secs,
                        elapsed_secs,
                        audio_secs / elapsed_secs
                    );
                }
                Err(e) => {
                    info!("Chunk decoding stopped: {}", e);
                    if let Some(debug) = &self.debug {
                        debug.chunk_failed(&self.chunker, index, &e.to_string());
                    }
                    self.failure = Some(e);
                }
            }
        }
    }
}
