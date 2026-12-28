use clap::Parser;
use std::path::PathBuf;

#[derive(Parser, Debug, Clone, Default)]
#[command(name = "handy", about = "Handy - Speech to Text")]
pub struct CliArgs {
    /// Start with the main window hidden
    #[arg(long)]
    pub start_hidden: bool,

    /// Disable the system tray icon
    #[arg(long)]
    pub no_tray: bool,

    /// Toggle transcription on/off (sent to the running instance, or starts
    /// recording once Handy has launched)
    #[arg(long)]
    pub toggle_transcription: bool,

    /// Toggle transcription with post-processing on/off (sent to the running
    /// instance, or starts recording once Handy has launched)
    #[arg(long)]
    pub toggle_post_process: bool,

    /// Cancel the current operation (sent to the running instance; does
    /// nothing if Handy isn't running yet)
    #[arg(long)]
    pub cancel: bool,

    /// Enable debug mode with verbose logging
    #[arg(long)]
    pub debug: bool,

    /// Transcribe this WAV (16 kHz mono) headlessly and exit. Runs the same
    /// batch transcription path as the app — no mic, no silence removal, no
    /// download (the model must already be installed). Long audio is still
    /// chunked at pauses, as in the app.
    #[arg(short = 'f', long, value_name = "WAV")]
    pub transcribe_file: Option<PathBuf>,

    /// Model id to load for --transcribe-file (default: the selected model).
    #[arg(long)]
    pub model: Option<String>,

    /// Hard-select the compute device for --transcribe-file by its registry
    /// index (see --list-devices). Omit to use the persisted accelerator
    /// setting. transcribe-cpp (whisper-family) models only.
    #[arg(long, value_name = "N")]
    pub device_index: Option<usize>,

    /// List the transcribe-cpp compute devices (with indices) and exit.
    #[arg(long)]
    pub list_devices: bool,

    /// List the available models (with ids) and exit. Pass an id to --model.
    /// Honors --json for machine-readable output.
    #[arg(long)]
    pub list_models: bool,

    /// Repeat the transcription N times (best_ms reports the fastest run).
    #[arg(long, value_name = "N")]
    pub repeat: Option<usize>,

    /// Benchmark the live chunked decoder on --transcribe-file's WAV instead
    /// of transcribing it in batch: the clip is fed frame by frame as fast as
    /// the decoder consumes it (no real-time pacing), and each chunk's cut
    /// and decode time plus the simulated delay after you stop talking are
    /// reported.
    #[arg(long)]
    pub bench_live: bool,

    /// Override the live chunking profile for --bench-live, as
    /// TARGET,MAX,MIN[,PAUSE[,LOOKBACK]] seconds (default: the chunk timing
    /// settings, 12,25,2.5,1.5).
    #[arg(long, value_name = "TARGET,MAX,MIN")]
    pub chunk_secs: Option<String>,

    /// With --bench-live: drive the real live chunked decoder (ChunkedDecode)
    /// over the clip instead of the simulated clock, and print its chunks and
    /// final text.
    #[arg(long)]
    pub bench_live_native: bool,

    /// Seconds of previous-chunk audio prepended to each --bench-live chunk.
    #[arg(long, value_name = "SECS", default_value_t = 0.0)]
    pub overlap_prev: f64,

    /// Seconds of next-chunk audio appended to each --bench-live chunk (its
    /// decode waits until that audio has been recorded).
    #[arg(long, value_name = "SECS", default_value_t = 0.0)]
    pub overlap_next: f64,

    /// Run the headless benchmark over every WAV in this directory instead of
    /// a single --transcribe-file. Loads the model once and appends one JSON
    /// row per (file, config) to --bench-out; existing rows are skipped.
    #[arg(long, value_name = "DIR")]
    pub bench_corpus: Option<PathBuf>,

    /// JSONL output for --bench-corpus (appended; resumable).
    #[arg(long, value_name = "JSONL")]
    pub bench_out: Option<PathBuf>,

    /// Config matrix JSON for --bench-corpus: {"configs": [{"name", "kind":
    /// "live"|"reference", "target", "max", "min", "pause", "lookback",
    /// "soft_max", "overlap_prev", "overlap_next"}]}.
    #[arg(long, value_name = "JSON")]
    pub bench_configs: Option<PathBuf>,

    /// With --bench-corpus: skip WAVs shorter than this many seconds.
    #[arg(long, value_name = "SECS", default_value_t = 0.0)]
    pub bench_min_secs: f64,

    /// With --bench-corpus: only score the VAD and report speech/pause
    /// statistics (no model load, no decode).
    #[arg(long)]
    pub bench_vad_only: bool,

    /// With --bench-corpus: keep each chunk's transcript text in live rows.
    #[arg(long)]
    pub bench_chunk_texts: bool,

    /// Emit --transcribe-file results as JSON.
    #[arg(long)]
    pub json: bool,
}
