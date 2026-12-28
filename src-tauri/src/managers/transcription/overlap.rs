//! Context overlap around live chunk cuts: decode inputs extended into the
//! previous chunk and/or the next chunk's audio, and the text stitching that
//! emits each word once.
//!
//! The chunker still decides the cuts; overlap only widens what each decode
//! hears. When the model reports word times (Cohere Transcribe 2 does), every
//! word is assigned to the chunk whose core span holds its midpoint, so
//! overlapped audio is decoded twice for context but emitted once and nothing
//! depends on the two decodes agreeing. Models without word times fall back
//! to removing the duplicated suffix/prefix text.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use transcribe_cpp::Transcript;

const RATE: usize = 16_000;
/// Audio kept behind the recording head for next-chunk lookahead: the
/// lookahead itself plus room for the cut confirmation lag (half a pause at
/// most) and a frame.
const RECENT_SLACK_SAMPLES: usize = 4 * RATE;

/// Extra audio fed to the decoder around each chunk's cut: `prev_secs` from
/// the end of the previous chunk, `next_secs` from the start of the next one.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct OverlapSpec {
    #[serde(default)]
    pub prev_secs: f64,
    #[serde(default)]
    pub next_secs: f64,
}

impl OverlapSpec {
    pub fn prev_samples(&self) -> usize {
        (self.prev_secs.max(0.0) * RATE as f64).round() as usize
    }

    pub fn next_samples(&self) -> usize {
        (self.next_secs.max(0.0) * RATE as f64).round() as usize
    }

    pub fn is_zero(&self) -> bool {
        self.prev_samples() == 0 && self.next_samples() == 0
    }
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

/// One decode input produced by [`OverlapAssembler`].
pub struct OverlapChunk {
    /// Audio to decode: previous context + core + next lookahead.
    pub input: Vec<f32>,
    /// Sample index of `input[0]` in the recording.
    pub input_start: usize,
    /// The chunk's own span in the recording.
    pub core_start: usize,
    pub core_end: usize,
}

struct QueuedCore {
    core: Vec<f32>,
    core_start: usize,
    core_end: usize,
    prev: Vec<f32>,
    input_start: usize,
}

/// Builds overlapped decode inputs for the live chunked path. Audio frames go
/// in as they arrive, chunks go in as the chunker cuts them, and a chunk comes
/// out once the lookahead audio after its cut has been recorded (or the
/// recording ends).
pub struct OverlapAssembler {
    prev: usize,
    next: usize,
    /// Audio from `recent_start` on, for next-chunk lookahead.
    recent: Vec<f32>,
    recent_start: usize,
    recorded: usize,
    /// The last `prev` samples before the next chunk's start.
    prev_tail: Vec<f32>,
    next_core_start: usize,
    /// End of the last chunk once the chunker has finished (its dropped
    /// trailing silence is not part of any chunk).
    chunked_end: Option<usize>,
    queued: VecDeque<QueuedCore>,
}

impl OverlapAssembler {
    pub fn new(spec: OverlapSpec) -> Self {
        Self {
            prev: spec.prev_samples(),
            next: spec.next_samples(),
            recent: Vec::new(),
            recent_start: 0,
            recorded: 0,
            prev_tail: Vec::new(),
            next_core_start: 0,
            chunked_end: None,
            queued: VecDeque::new(),
        }
    }

    pub fn overlapped(&self) -> bool {
        self.prev > 0 || self.next > 0
    }

    /// Adds audio frames as they reach the chunker.
    pub fn push_audio(&mut self, pcm: &[f32]) {
        self.recorded += pcm.len();
        if self.next == 0 {
            return;
        }
        self.recent.extend_from_slice(pcm);
        let cap = self.next + RECENT_SLACK_SAMPLES;
        if self.recent.len() > cap {
            let drop = self.recent.len() - cap;
            self.recent.drain(..drop);
            self.recent_start += drop;
        }
    }

    /// A chunk the chunker cut, in order.
    pub fn emit_chunk(&mut self, core: Vec<f32>) {
        let core_start = self.next_core_start;
        let core_end = core_start + core.len();
        self.next_core_start = core_end;
        let prev = if self.prev > 0 {
            self.prev_tail.clone()
        } else {
            Vec::new()
        };
        let input_start = core_start - prev.len();
        if self.prev > 0 {
            self.prev_tail.extend_from_slice(&core);
            if self.prev_tail.len() > self.prev {
                let drop = self.prev_tail.len() - self.prev;
                self.prev_tail.drain(..drop);
            }
        }
        self.queued.push_back(QueuedCore {
            core,
            core_start,
            core_end,
            prev,
            input_start,
        });
    }

    /// The chunker finished: nothing follows the chunks emitted so far.
    pub fn mark_finished(&mut self) {
        self.chunked_end = Some(self.next_core_start);
    }

    /// Chunks whose decode input is ready, in order. While recording that is
    /// every chunk whose lookahead audio (`next` samples after its cut) has
    /// arrived; on `flush` (after [`mark_finished`](Self::mark_finished)) the
    /// lookahead stops at the end of the last chunk, so a dropped trailing
    /// silence is never appended.
    pub fn take_ready(&mut self, flush: bool) -> Vec<OverlapChunk> {
        let mut ready = Vec::new();
        while let Some(front) = self.queued.front() {
            let want_end = front.core_end + self.next;
            if !flush && self.recorded < want_end {
                break;
            }
            let limit = if flush {
                self.chunked_end.unwrap_or(self.recorded).min(self.recorded)
            } else {
                self.recorded
            };
            let lookahead_end = want_end.min(limit);
            let q = self.queued.pop_front().expect("front exists");
            let lookahead = self.recent_slice(q.core_end, lookahead_end);
            let mut input = q.prev;
            let input_start = q.input_start;
            input.extend_from_slice(&q.core);
            input.extend_from_slice(&lookahead);
            ready.push(OverlapChunk {
                input,
                input_start,
                core_start: q.core_start,
                core_end: q.core_end,
            });
        }
        ready
    }

    fn recent_slice(&self, from: usize, to: usize) -> Vec<f32> {
        if to <= from || from < self.recent_start {
            return Vec::new();
        }
        let a = from - self.recent_start;
        let b = (to - self.recent_start).min(self.recent.len());
        if a >= b {
            return Vec::new();
        }
        self.recent[a..b].to_vec()
    }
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

/// The words of `transcript` whose midpoint falls in the chunk's core span
/// `[core_start, core_end)` (relative to the recording; word times are
/// relative to the decode input starting at `input_start`). With `is_last`,
/// words past the core end are kept too. `None` when the transcript has text
/// but no word times.
fn core_units(
    transcript: &Transcript,
    input_start: usize,
    core_start: usize,
    core_end: usize,
    is_last: bool,
) -> Option<(Vec<Unit>, usize)> {
    if transcript.words.is_empty() {
        return transcript.text.trim().is_empty().then_some((Vec::new(), 0));
    }
    let mut kept = Vec::new();
    let mut dropped = 0usize;
    for word in &transcript.words {
        let abs0 = input_start as i64 + word.t0_ms.max(0) * 16;
        let abs1 = input_start as i64 + word.t1_ms.max(0) * 16;
        let mid = (abs0 + abs1) / 2;
        let keep = mid >= core_start as i64 && (mid < core_end as i64 || is_last);
        if keep {
            kept.push(word_unit(&word.text));
        } else {
            dropped += 1;
        }
    }
    Some((kept, dropped))
}

/// The chunk's own text (its core span) from a decode that heard overlap
/// context. Falls back to the whole transcript text when the model gave no
/// word times.
pub fn core_text(
    transcript: &Transcript,
    input_start: usize,
    core_start: usize,
    core_end: usize,
) -> String {
    match core_units(transcript, input_start, core_start, core_end, false) {
        Some((units, _)) => join_units(&units),
        None => transcript.text.clone(),
    }
}

fn overlap_secs(prev_input: (usize, usize), input: (usize, usize)) -> f64 {
    let start = prev_input.0.max(input.0);
    let end = prev_input.1.min(input.1);
    end.saturating_sub(start) as f64 / RATE as f64
}

/// Joins overlapped chunk transcripts. When the model reports word times,
/// every word is assigned to the chunk whose core span holds its midpoint:
/// each word is emitted once, from the decode that had overlap context around
/// it, and nothing depends on the two decodes agreeing on the overlapped
/// text. Falls back to text suffix/prefix dedupe when word times are missing.
pub fn stitch_transcripts(
    transcripts: &[Transcript],
    cores: &[(usize, usize)],
    inputs: &[(usize, usize)],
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
            let (core_start, core_end) = cores.get(i).copied().unwrap_or((0, 0));
            let input_start = inputs.get(i).map(|input| input.0).unwrap_or(0);
            let (units, dropped) =
                core_units(transcript, input_start, core_start, core_end, i + 1 == n)
                    .unwrap_or_default();
            summary.words_kept += units.len();
            summary.words_dropped += dropped;
            deduped[i] = dropped;
            texts.push(join_units(&units));
        }
        return (join_texts(&texts), deduped, summary);
    }
    let texts: Vec<&str> = transcripts.iter().map(|t| t.text.as_str()).collect();
    let overlaps: Vec<f64> = (0..n)
        .map(|i| {
            if i == 0 {
                0.0
            } else {
                overlap_secs(
                    inputs.get(i - 1).copied().unwrap_or((0, 0)),
                    inputs.get(i).copied().unwrap_or((0, 0)),
                )
            }
        })
        .collect();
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

#[cfg(test)]
mod tests {
    use super::*;
    use transcribe_cpp::Word;

    fn word(t0_ms: i64, t1_ms: i64, text: &str) -> Word {
        Word {
            t0_ms,
            t1_ms,
            text: text.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn assembler_adds_prev_and_next_context_and_clamps_at_release() {
        // Chunks of 0.5 s, 1.0 s, 1.0 s; 0.5 s prev and next overlap.
        let spec = OverlapSpec {
            prev_secs: 0.5,
            next_secs: 0.5,
        };
        let mut assembler = OverlapAssembler::new(spec);
        let frame = 256usize;
        let total = 40_000usize;
        let audio: Vec<f32> = (0..total).map(|i| i as f32).collect();
        let mut ready = Vec::new();
        // Feed 16 ms frames; emit chunks at 8k, 24k and finish at 40k.
        let mut emitted = 0usize;
        for (start, end) in [(0, 8000), (8000, 24000), (24000, 40000)] {
            for frame_start in (start..end).step_by(frame) {
                let frame_end = (frame_start + frame).min(end);
                assembler.push_audio(&audio[frame_start..frame_end]);
                if frame_end == end && emitted < 2 {
                    assembler.emit_chunk(audio[start..end].to_vec());
                    emitted += 1;
                    ready.extend(assembler.take_ready(false));
                }
            }
        }
        // First chunk: no prev, 0.5 s lookahead into chunk 2. It only becomes
        // ready once that lookahead has been recorded (during chunk 2).
        assert_eq!(ready.len(), 1, "the first chunk decodes while recording");
        assert_eq!(ready[0].input_start, 0);
        assert_eq!((ready[0].core_start, ready[0].core_end), (0, 8000));
        assert_eq!(ready[0].input.len(), 16_000);
        assert_eq!(ready[0].input, audio[0..16000]);
        // The middle chunk waits for its own lookahead; the release finishes
        // it and the last chunk (prev overlap only, no lookahead past core).
        assembler.emit_chunk(audio[24000..40000].to_vec());
        assembler.mark_finished();
        ready.extend(assembler.take_ready(true));
        assert_eq!(ready.len(), 3);
        assert_eq!(ready[1].input_start, 0);
        assert_eq!((ready[1].core_start, ready[1].core_end), (8000, 24000));
        assert_eq!(ready[1].input.len(), 32_000);
        assert_eq!(ready[1].input, audio[0..32000]);
        assert_eq!(ready[2].input_start, 16000);
        assert_eq!((ready[2].core_start, ready[2].core_end), (24000, 40000));
        assert_eq!(ready[2].input, audio[16000..40000]);
    }

    #[test]
    fn assembler_does_not_look_into_a_dropped_tail() {
        // One 0.5 s chunk followed by a speechless tail the chunker drops:
        // release must not append the tail as lookahead.
        let mut assembler = OverlapAssembler::new(OverlapSpec {
            prev_secs: 0.0,
            next_secs: 1.0,
        });
        let audio: Vec<f32> = (0..40_000).map(|i| i as f32).collect();
        assembler.push_audio(&audio[..8000]);
        assembler.emit_chunk(audio[..8000].to_vec());
        assert!(assembler.take_ready(false).is_empty());
        assembler.push_audio(&audio[8000..]);
        // Chunker.finish() dropped the rest: no more chunks, chunked_end = 8000.
        assembler.mark_finished();
        let ready = assembler.take_ready(true);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].input, audio[..8000]);
    }

    #[test]
    fn assembler_without_overlap_passes_chunks_through() {
        let mut assembler = OverlapAssembler::new(OverlapSpec::default());
        assert!(!assembler.overlapped());
        let audio: Vec<f32> = (0..4000).map(|i| i as f32).collect();
        assembler.push_audio(&audio[..2000]);
        assembler.emit_chunk(audio[..2000].to_vec());
        let ready = assembler.take_ready(false);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].input, audio[..2000]);
        assert_eq!(
            (ready[0].input_start, ready[0].core_start, ready[0].core_end),
            (0, 0, 2000)
        );
    }

    #[test]
    fn stitch_assigns_words_by_midpoint_in_core_span() {
        // Chunk 1 input [0, 16000) = 0..1 s, core [0, 8000) = 0..0.5 s.
        // Chunk 2 input [0, 24000) = 0..1.5 s, core [8000, 24000) = 0.5..1.5 s.
        let chunk1 = Transcript {
            text: "hello world next".to_string(),
            words: vec![
                word(0, 300, "hello"),
                word(300, 600, "world"),
                word(700, 1000, "next"),
            ],
            ..Default::default()
        };
        let chunk2 = Transcript {
            text: "hello world next chunk".to_string(),
            words: vec![
                word(0, 300, "hello"),
                word(300, 600, "world"),
                word(700, 1000, "next"),
                word(1100, 1400, "chunk"),
            ],
            ..Default::default()
        };
        let transcripts = [chunk1, chunk2];
        let cores = [(0usize, 8000usize), (8000, 24000)];
        let inputs = [(0usize, 16000usize), (0, 24000)];
        let (text, deduped, summary) = stitch_transcripts(&transcripts, &cores, &inputs);
        assert_eq!(text, "hello world next chunk");
        assert_eq!(summary.mode, "timestamps");
        assert_eq!(summary.words_kept, 4);
        assert_eq!(summary.words_dropped, 3);
        assert_eq!(deduped, vec![1, 2]);
        // Per-chunk preview text only covers the chunk's own core span.
        assert_eq!(core_text(&transcripts[0], 0, 0, 8000), "hello world");
        assert_eq!(core_text(&transcripts[1], 0, 8000, 24000), "next chunk");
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
}
