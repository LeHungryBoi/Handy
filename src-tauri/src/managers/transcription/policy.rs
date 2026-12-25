//! How audio is decoded: the one place the model's traits and the settings
//! choose between streaming, long-form chunking and a single run.

use crate::engine_supervisor::LoadedInfo;

/// What a model can do that decides how its audio is decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelTraits {
    /// Decodes audio incrementally as it is recorded.
    pub streaming: bool,
    /// Handles long audio itself in one run (whisper, cohere); batch stays a
    /// single run, live uses the longer chunk profile.
    pub long_form: bool,
}

impl ModelTraits {
    /// The loaded model's own traits: the authority once a model is loaded.
    pub fn of(info: &LoadedInfo) -> Self {
        Self {
            streaming: info.capabilities.supports_streaming,
            long_form: info.supports_long_form,
        }
    }
}

/// How a recording is decoded while it is still going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveDecode {
    /// The model decodes the audio as it arrives.
    Stream,
    /// Long audio is cut at pauses and each chunk decoded once its cut is
    /// certain.
    Chunked,
    /// Nothing until the recording stops; then it is decoded in batch.
    None,
}

/// How a whole clip is decoded: a recording without a live result, a
/// re-transcribed history entry, or a file from the CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchDecode {
    /// Cut at pauses into chunks of about 30 s, each decoded in turn; a clip
    /// of 40 s or less is one chunk.
    Chunked,
    /// One run.
    Whole,
}

/// Streaming wins: a streaming model handles long audio itself. Otherwise,
/// when long-form chunking is on, every non-streaming model decodes live in
/// pause-cut chunks: short chunks for ordinary models, longer chunks for
/// models with native long-form support (the profile is picked in `live.rs`
/// from the model's traits). With chunking off, nothing decodes live.
pub fn live_decode(model: ModelTraits, long_form_chunking: bool) -> LiveDecode {
    if model.streaming {
        LiveDecode::Stream
    } else if long_form_chunking {
        LiveDecode::Chunked
    } else {
        LiveDecode::None
    }
}

/// As live, except that a streaming model takes a whole clip in one run, as
/// it did before long-form chunking existed.
pub fn batch_decode(model: ModelTraits, long_form_chunking: bool) -> BatchDecode {
    if long_form_chunking && !model.long_form && !model.streaming {
        BatchDecode::Chunked
    } else {
        BatchDecode::Whole
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn traits(streaming: bool, long_form: bool) -> ModelTraits {
        ModelTraits {
            streaming,
            long_form,
        }
    }

    #[test]
    fn live_decode_chunks_every_non_streaming_model_when_enabled() {
        // Native long-form models decode live with the long-chunk profile too.
        assert_eq!(live_decode(traits(false, true), true), LiveDecode::Chunked);
        assert_eq!(live_decode(traits(false, false), true), LiveDecode::Chunked);
        // With chunking off nothing decodes live; batch runs after release.
        assert_eq!(live_decode(traits(false, true), false), LiveDecode::None);
        assert_eq!(live_decode(traits(false, false), false), LiveDecode::None);
        // Streaming still wins.
        assert_eq!(live_decode(traits(true, false), true), LiveDecode::Stream);
        assert_eq!(live_decode(traits(true, true), true), LiveDecode::Stream);
    }

    #[test]
    fn batch_decode_keeps_long_form_whole() {
        assert_eq!(batch_decode(traits(false, true), true), BatchDecode::Whole);
        assert_eq!(
            batch_decode(traits(false, false), true),
            BatchDecode::Chunked
        );
        assert_eq!(batch_decode(traits(false, true), false), BatchDecode::Whole);
    }
}
