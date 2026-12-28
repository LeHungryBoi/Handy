# Live chunking aggressiveness × context overlap — experiment report

2026-12-28. Experiments run on an isolated `git worktree` (`chunk-exp` branch, merged
into `debug-overlay` afterwards). The resulting overlap mechanism and the four
"Chunking Strategy" presets are described in `FORK_MAINTENANCE.md`
("Live chunk overlap + chunking strategy presets").

## Setup

- **Corpus**: 195 saved recordings from the production profile, hardlinked into a
  frozen snapshot (`D:\BuildTools\Cache\chunk-exp\corpus`): **3534 s / 58.9 min**,
  9281 reference words, 8 recordings containing Chinese, median 9.65 s, longest 208 s
  (5 recordings ≥ 80 s, 21 recordings ≥ 40 s).
- **Model / runtime**: Cohere Transcribe 2 Nano Q8_0, Vulkan (RX 580), earshot VAD,
  settings copied into an isolated `APPDATA` so the live app's store was untouched.
- **Reference text**: whole-clip batch decode of each recording (`-f --json` /
  `TranscriptionManager::transcribe`).
- **WER**: word-level Levenshtein; CJK characters count as tokens; punctuation and
  case stripped; Handy's universal + English filler words stripped. Reported as
  corpus WER (sum errors / sum reference tokens), macro WER (mean per-file),
  files >10 % WER, exact-match files.
- **Latency model** (`--bench-live` / corpus runner): chunks are fed as recorder
  16 ms frames, decoded in order on a simulated real-time clock. Reported per
  configuration: `release` (seconds from you stopping to the final text: mean / p95 /
  max over recordings), `stale` (longest time a chunk's text trails its cut while
  recording), `backlog` (decoder behind the audio clock), total decode time.
- **Overlap semantics**:
  - `prev`: decode input of chunk *i* = `[start_i - prev, end_i]` (previous chunk's
    tail prepended). No extra wait.
  - `next`: decode input = `[start_i - prev, end_i + next]` (following audio
    appended). The chunk's decode waits until that lookahead audio is recorded, so
    its text appears `next` seconds later while recording; the last chunk never has
    lookahead (release latency is essentially unchanged).
  - Overlapped audio is decoded twice for context, emitted once: Cohere Transcribe 2
    returns word timestamps (`transcript.words`, `TimestampKind::Auto` resolves to
    `WORD`), so every word is assigned to the chunk whose core span contains its
    midpoint. Text suffix/prefix matching is only a fallback for models without word
    timestamps (it was fragile and never used on Cohere in the final runs).
- **Harness additions** (kept on `debug-overlay`): `--bench-corpus DIR --bench-out
  JSONL --bench-configs JSON` (loads the model once, appends rows, resumable),
  `--bench-vad-only` (pause statistics without decoding), `--bench-min-secs`,
  `--overlap-prev/--overlap-next`, `--bench-live-native` (drives the real
  `ChunkedDecode` live path over a WAV).

## 1. Pause statistics (earshot VAD, as the chunker sees them)

- 859 speech segments: median 2.76 s, mean 3.63 s, p90 7.44 s, p95 9.92 s, p99
  16.2 s, max 60.8 s (one 82 s recording is two segments).
- 664 pauses between speech segments: median **0.40 s**, mean 0.41 s, p10 0.15 s,
  p25 0.26 s, p75 0.58 s, p90 0.69 s, p95 0.72 s, **max 0.79 s** (plus one 1.64 s
  outlier).
- Pause histogram: 0.0–0.1 s 2.4 %, 0.1–0.2 s 15.5 %, 0.2–0.3 s 15.7 %, 0.3–0.4 s
  15.2 %, 0.4–0.5 s 12.3 %, **0.5–0.7 s 31.5 %**, 0.7–1.0 s 7.2 %, 1.0–1.5 s 0,
  ≥1.5 s 1.
- Pauses ≥ threshold: 0.3 s → 441 (7.5/min, in 116 recordings), 0.4 s → 340
  (5.8/min), 0.5 s → 258 (4.4/min, 98 recordings), 0.7 s → 49 (0.83/min, 29
  recordings), 1.0 s → **1**, 1.5 s → 1.
- 61 recordings have no pauses; leading silence mean 0.34 s (max 1.38 s), trailing
  silence mean 0.07 s.
- Implication: the current default pause threshold of 1.0 s almost never fires on
  this microphone; 0.5 s cuts ~4.4 times/min, 0.3 s ~7.5 times/min. The default
  profile's cuts are driven by the 25 s soft cap (next pause ≥ 0.4 s) and the 3 s
  lookback, not by the pause threshold.

## 2. Chunking aggressiveness sweep (all 195 recordings, no overlap)

| Config (target/max/min, pause, lookback, soft) | WER % | macro % | >10 % files | exact | chunks | decode s | release mean/p95/max s | stale p95/max s | backlog s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A 4/7/1.5, p0.3, hard | 3.26 | 2.52 | 12 | 110 | 980 | 334.9 | 0.33/0.52/1.03 | 0.62/1.03 | 0.28 |
| A 4/7/1.5, p0.3, soft 40 | 2.51 | 2.04 | 11 | 121 | 840 | 309.9 | 0.39/0.84/1.40 | 0.98/2.50 | 0.00 |
| B 6/10/2.5, p0.5, hard | 2.86 | 2.16 | 12 | 115 | 698 | 292.5 | 0.37/0.64/1.85 | 0.78/1.88 | 0.19 |
| B 6/10/2.5, p0.5, soft 40 | 2.37 | 1.80 | 11 | 126 | 628 | 277.2 | 0.42/0.86/1.62 | 1.10/2.48 | 0.00 |
| **C 12/25/2.5, p1.0, soft 40 (current default)** | **0.81** | **0.40** | **2** | **167** | **267** | **217.2** | **0.65/1.35/1.63** | **1.67/2.48** | **1.34** |
| D 12/25/2.5, p1.5, hard | 0.80 | 0.25 | 0 | 169 | 266 | 216.5 | 0.64/1.27/1.49 | 1.49/1.79 | 0.84 |

English-only WER: A 3.16, A_soft 2.40, B 2.74, B_soft 2.23, C 0.70, D 0.79 %.
Release on multi-chunk files only: C 0.79/1.50/1.63, D 0.78/1.38/1.42,
B 0.38/0.62/1.85, A 0.34/0.51/1.03.

Aggressive chunking roughly halves release-to-text (0.65 → 0.33–0.42 s mean) but
raises WER from ~0.8 % to 2.4–3.3 %, puts 11–12 recordings over 10 % WER (vs 0–2),
and increases total decode time by 30–55 % (more chunks, more per-chunk overhead).

## 3. Overlap grid (21 recordings ≥ 40 s, 1536 s; WER % on this subset)

| Profile | none | prev0.5 | prev1 | prev2 | next0.5 | next1 | next2 | both0.5 | both1 | both2 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A 4/7/1.5, p0.3 | 3.29 | 2.71 | 3.18 | 2.44 | 3.15 | 2.69 | 2.76 | 2.69 | 3.01 | **2.04** |
| B 6/10/2.5, p0.5 | 2.85 | 2.74 | 2.44 | 2.55 | 2.71 | 2.71 | 2.41 | 2.39 | **2.13** | 2.16 |
| C 12/25/2.5, p1.0, soft 40 | 1.11 | 1.25 | 1.55 | 1.21 | 1.25 | 1.23 | 0.97 | 1.37 | 1.58 | 1.09 |

Latency on the subset: prev-only keeps `stale` identical to the base and adds
~2–26 % decode time. Next lookahead adds `N` seconds of staleness (e.g. A_next1
stale p95 1.49 s vs 0.59 s, B_next2 2.76 s vs 0.73 s, C_next2 3.57 s vs 2.15 s) and
8–40 % decode time; release changes little (the last chunk has no lookahead). For C,
overlap is noise to slightly negative (1.11 % base, best next2 0.97 %).

## 4. Full-corpus confirmations (all 195 recordings)

| Config | WER % | macro % | >10 % | exact | decode s | release mean/p95/max s | stale p95/max s | English WER % |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A_both2 (4/7/1.5, p0.3, prev2+next2) | 2.66 | 2.23 | 8 | 126 | 445.4 | 0.46/0.80/1.17 | 2.59/2.77 | 2.04 |
| B_prev1 (6/10/2.5, p0.5, prev1, hard) | 2.48 | 1.76 | 4 | 121 | 282.8 | 0.36/0.58/0.70 | 0.72/0.83 | 2.27 |
| B_both1 (6/10/2.5, p0.5, prev1+next1, hard) | 2.25 | 1.55 | 4 | 130 | 308.8 | 0.37/0.60/0.76 | 1.53/1.80 | 2.01 |
| C_next2 (current, next2) | 0.78 | 0.45 | 2 | 167 | 223.8 | 0.66/1.40/1.85 | 3.45/4.23 | — |
| C_both2 (current, prev2+next2) | 0.78 | 0.37 | 0 | 167 | 232.6 | 0.69/1.45/3.27 | 3.48/5.57 | — |
| D_both2 (12/25/2.5, p1.5, prev2+next2) | 0.82 | 0.34 | 0 | 169 | 228.1 | 0.66/1.30/1.57 | 3.17/3.90 | — |
| B_soft40_prev1 (6/10/2.5, p0.5, prev1, soft 40) | 2.23 | 1.56 | 5 | 130 | 277.3 | 0.42/0.83/1.39 | 1.08/2.44 | — |
| B_soft40_both1 (6/10/2.5, p0.5, prev1+next1, soft 40) | 2.12 | 1.41 | 5 | 134 | 310.8 | 0.44/0.89/1.39 | 1.85/3.34 | — |

Rows with `soft 40` match what the live app actually runs for native long-form
models (Cohere, Whisper), which always get the 40 s soft-max ceiling.

## 5. Conclusions

- Overlap helps aggressive chunking modestly: A/B WER drops 0.4–0.7 pp, tail
  recordings >10 % WER fall from 12 to 4–8, exact files rise by 10–15. It does not
  close the gap to the 12/25/2.5 profile (~0.8 %): the best fast+overlap combo stays
  around 2.1–2.2 %.
- `prev` overlap is the efficient half: no staleness penalty, small decode cost,
  most of the gain. `next` lookahead buys a little extra accuracy (B_soft40:
  2.23 → 2.12 %) and costs `next` seconds of on-screen text delay plus decode time;
  release-to-text is essentially unchanged.
- Overlap on the accuracy-first profile does not help (C/D: 0.78–0.82 % vs 0.80–0.81 %)
  while adding 1.8–3 s of staleness and 3–7 % decode time, so its default is 0.
- Text-only overlap stitching is fragile (different boundary transcriptions produce
  duplicated text). Cohere Transcribe 2's word timestamps make overlap usable by
  assigning each word to one chunk's core span.
- Accuracy remains the right default (C/D: 0.8 %, release 0.65/1.35/1.63 s).
  The fastest useful compromise is `6/10/2.5, pause 0.5 + prev1` (2.23 % WER,
  release 0.42/0.83/1.39 s, no extra text lag); adding `next1` gives 2.12 % WER with
  ~1 s of text lag while recording.

## 6. Shipped presets (Settings → Advanced → Transcription → Chunking Strategy)

| Preset | Values | WER % | release mean/p95/max s | stale p95 s |
| --- | --- | --- | --- | --- |
| Accuracy First (default) | 12/25/2.5, pause 1.0, overlap 0/0 | 0.81 | 0.65/1.35/1.63 | 1.67 |
| Balanced + Context Before | 6/10/2.5, pause 0.5, prev 1 s | 2.23 | 0.42/0.83/1.39 | 1.08 |
| Fast + Context Both Sides | 6/10/2.5, pause 0.5, prev 1 s + next 1 s | 2.12 | 0.44/0.89/1.39 | 1.85 |
| Fastest | 4/7/1.5, pause 0.3, overlap 0/0 | 2.51 | 0.39/0.84/1.40 | 0.98 |

Plus two free-form sliders `Chunk Context Before` / `Chunk Context After (Lookahead)`
(0–3 s, default 0) and a `Custom` state derived from the current values.

## 7. Data and reproduction

- Raw rows: `D:\BuildTools\Cache\chunk-exp\results\vad.jsonl`, `full.jsonl`,
  `overlap.jsonl`; summaries `full_score.txt`, `overlap_score.txt`,
  `*_summary.json`; scoring scripts in `D:\BuildTools\Cache\chunk-exp\scripts\`.
- Matrices: `matrix_profiles.json`, `matrix_overlap.json`, `matrix_overlap_b.json`,
  `matrix_confirm*.json` in `D:\BuildTools\Cache\chunk-exp\`.
- Reproduce: build the worktree (`bun run tauri build --no-bundle`), copy `handy.exe`
  plus the runtime DLLs (`ggml*.dll`, `transcribe.dll`, `handy_app_lib.dll`, MSVC
  runtime DLLs) into a folder, set `APPDATA` to an isolated settings copy and run:
  - pause stats: `handy-exp.exe --bench-corpus <corpus> --bench-out results/vad.jsonl --bench-vad-only`
  - sweep: `handy-exp.exe --bench-corpus <corpus> --bench-out results/full.jsonl --bench-configs matrix_profiles.json`
  - single clip: `handy-exp.exe -f clip.wav --bench-live --chunk-secs 6,10,2.5,0.5,3 --overlap-prev 1 --overlap-next 1 --json`
  - real live path: add `--bench-live-native` (drives `ChunkedDecode`; on a 116 s
    recording its text matched the simulation byte-for-byte with 1+1 s and 2+2 s
    overlap).
- Live-path validation and unit tests live in `overlap.rs` (`OverlapAssembler`,
  `stitch_transcripts`, `core_text`), `bench.rs` (`overlap_inputs`), `settings.rs`
  (`live_chunk_overlap_defaults_off_and_clamps`).
