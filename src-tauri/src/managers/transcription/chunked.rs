//! Long-form chunked decoding, shared by a live recording and a batch clip:
//! both cut the same audio at the same pauses and decode it the same way.

use std::time::Instant;

use log::info;
use transcribe_cpp::Transcript;

use super::debug::DebugReporter;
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
    transcripts: Vec<Transcript>,
    /// Samples in the chunks handled so far (start offset of the next chunk).
    decoded_samples: usize,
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
        profile: ChunkProfile,
        debug: Option<DebugReporter>,
    ) -> Self {
        // The VAD is only loaded if the audio turns out long enough to cut.
        let app_handle = tm.app_handle.clone();
        Self {
            tm,
            mark,
            setup,
            chinese_script: get_settings(&tm.app_handle).chinese_script,
            model_id: model_id.to_string(),
            chunker: Chunker::with_profile(
                Box::new(move || create_detector(backend, &app_handle)),
                profile,
            ),
            transcripts: Vec::new(),
            decoded_samples: 0,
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
            ChunkProfile::BATCH,
            None,
        );
        decode.push(audio);
        decode.finish()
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

    /// Adds audio, decoding each chunk it makes certain.
    pub(super) fn push(&mut self, pcm: Vec<f32>) {
        if self.failure.is_some() {
            return;
        }
        let chunks = self.chunker.push(pcm);
        if let Some(debug) = &self.debug {
            debug.tick(&self.chunker, "recording", false);
        }
        self.decode(chunks);
    }

    /// Decodes what is left. Every chunk's transcript in order and the setup
    /// they ran with, or the run that failed or was cancelled.
    pub(super) fn finish(mut self) -> Result<(Vec<Transcript>, RunSetup), EngineError> {
        if self.failure.is_none() {
            let chunks = self.chunker.finish();
            if let Some(debug) = &self.debug {
                debug.tick(&self.chunker, "finalizing", true);
            }
            self.decode(chunks);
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
        Ok((self.transcripts, *setup))
    }

    fn decode(&mut self, chunks: Vec<Vec<f32>>) {
        for chunk in chunks {
            if self.failure.is_some() {
                return;
            }
            // Chunks decode one at a time on this worker: while one runs, the
            // audio frames arriving behind it queue on the stream channel.
            let start = self.decoded_samples;
            let end = start + chunk.len();
            self.chunks_handled += 1;
            let index = self.chunks_handled;
            if let Some(debug) = &self.debug {
                debug.chunk_started(
                    &self.chunker,
                    index,
                    start as f64 / 16_000.0,
                    end as f64 / 16_000.0,
                );
            }
            // The first chunk picks the language for every chunk.
            let setup = self.setup.resolve(self.tm, &chunk);
            let run_options = setup.run_options.clone();
            let settings = get_settings(&self.tm.app_handle);
            let preview_script =
                PreviewScript::new(self.chinese_script, &setup.output_language(&settings, None));
            let audio_secs = chunk.len() as f64 / 16_000.0;
            let started = Instant::now();
            match self
                .tm
                .run_batch(self.mark, chunk, &run_options, &self.model_id)
            {
                Ok(transcript) => {
                    let chars = transcript.text.chars().count();
                    let (preview_text, _) = preview_script.convert(&transcript.text, "");
                    self.transcripts.push(transcript);
                    self.decoded_samples = end;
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
