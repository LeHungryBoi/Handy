import React from "react";
import type { ChunkDebugInfo, DecodeDebugEvent } from "@/bindings";

interface DebugOverlayProps {
  debug: DecodeDebugEvent | null;
  levels: number[];
  captureReady: boolean;
  visible: boolean;
  position: "top" | "bottom";
  direction: "ltr" | "rtl";
  cancelLabel: string;
  onCancel: () => void;
}

const fmtSecs = (s: number) => `${s.toFixed(1)}s`;
const fmtSecs2 = (s: number) => `${s.toFixed(2)}s`;
const fmtMs = (ms: number) => `${(ms / 1000).toFixed(2)}s`;
const fmtTime = (s: number) =>
  `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
/** Playhead clock with tenths, e.g. `0:19.7`. */
const fmtTimeTenths = (s: number) => {
  const t = Math.max(0, Math.floor(s * 10));
  const sec = Math.floor((t % 600) / 10);
  return `${Math.floor(t / 600)}:${String(sec).padStart(2, "0")}.${t % 10}`;
};

const clampPct = (part: number, total: number) =>
  Math.max(0, Math.min(100, (part / total) * 100));
const pct = (part: number, total: number) => `${clampPct(part, total)}%`;

const chunkTitle = (c: ChunkDebugInfo) => {
  const range = `#${c.index} ${fmtSecs(c.gated_start_secs)}–${fmtSecs(c.gated_end_secs)} · ${c.state}`;
  if (c.state === "done") {
    return `${range} · ${c.elapsed_ms ?? 0}ms · ${(c.realtime_factor ?? 0).toFixed(1)}x RT`;
  }
  if (c.state === "failed") return `${range} · ${c.error ?? "failed"}`;
  return `${range}…`;
};

/** Live VAD state as a short label + color class. */
const vadNow = (debug: DecodeDebugEvent) => {
  if (debug.vad_failed) return { label: "VAD failed", cls: "failed" };
  if (debug.vad_state === "speech") return { label: "SPEAKING", cls: "speech" };
  if (debug.vad_state === "silence") {
    return {
      label: `silence ${fmtSecs2(debug.current_gap_secs)}`,
      cls: "silence",
    };
  }
  return { label: "waiting for audio", cls: "idle" };
};

/** Raw-input monitor state: VAD ON/OFF wording for the sliding window strip. */
const rawNow = (debug: DecodeDebugEvent) => {
  if (debug.vad_failed) return { label: "VAD failed", cls: "failed" };
  if (debug.vad_state === "speech") return { label: "VAD ON", cls: "speech" };
  if (debug.vad_state === "silence") {
    return {
      label: `silence ${fmtSecs2(debug.current_gap_secs)}`,
      cls: "silence",
    };
  }
  return { label: "waiting for audio", cls: "idle" };
};

const vadPercents = (debug: DecodeDebugEvent) => {
  const total = debug.speech_secs + debug.silence_secs;
  const speech = total > 0 ? Math.round((debug.speech_secs / total) * 100) : 0;
  return { speech, silence: total > 0 ? 100 - speech : 0 };
};

/** Track inner height in px (kept in sync with `.dbg-track` in the CSS). */
const TRACK_H = 38;
/** Raw window track inner height in px (kept in sync with `.dbg-raw-track`). */
const RAW_TRACK_H = 12;
/** Above this many buckets the waveform is peak-grouped so the DOM stays small. */
const MAX_BARS = 420;
/** Above this many frames the raw window is grouped so the DOM stays small. */
const MAX_RAW_BARS = 420;
/** Candidate ruler spans in seconds; the smallest one that fits the recording wins. */
const SPANS = [
  15, 20, 30, 45, 60, 90, 120, 180, 240, 300, 420, 600, 900, 1200, 1800, 2400,
  3000, 3600,
];
const TICK_STEPS = [
  1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400,
];

/** Visible span: a nice value >= max(recorded * 1.05, 15); grows only when passed. */
const niceSpan = (recorded: number) => {
  const need = Math.max(recorded * 1.05, SPANS[0]);
  for (const s of SPANS) if (s >= need) return s;
  return Math.ceil(need / 900) * 900;
};

/** Tick step giving ~5-7 ticks across the span (ties prefer the coarser step). */
const niceStep = (span: number) => {
  let best = TICK_STEPS[TICK_STEPS.length - 1];
  let bestDiff = Infinity;
  for (const step of TICK_STEPS) {
    const diff = Math.abs(span / step - 6);
    if (diff <= bestDiff) {
      bestDiff = diff;
      best = step;
    }
  }
  return best;
};

/** Peak amplitude per rendered bar of the speech-gated waveform (grouped when dense). */
const waveBars = (debug: DecodeDebugEvent): number[] => {
  const wf = debug.waveform ?? [];
  const group = Math.max(1, Math.ceil(wf.length / MAX_BARS));
  const bars: number[] = [];
  for (let i = 0; i < wf.length; i += group) {
    let peak = 0;
    const end = Math.min(i + group, wf.length);
    for (let j = i; j < end; j++) {
      const p = wf[j];
      if (p > peak) peak = p;
    }
    bars.push(Math.max(0, Math.min(1, peak)));
  }
  return bars;
};

interface RawBar {
  peak: number;
  vad: number | null;
  /** Right edge as a fraction (0..1) of the window width; newest sits at 1. */
  right: number;
  /** Width as a fraction of the window width. */
  width: number;
}

/**
 * Bars of the raw sliding window, right-aligned (newest at the right edge):
 * element i sits at x = 1 - (n - i) * window_bucket_secs / window_secs. Dense
 * windows are frame-grouped (max peak, max VAD) so the DOM stays small.
 */
const rawBars = (debug: DecodeDebugEvent): RawBar[] => {
  const wf = debug.window_waveform ?? [];
  const vads = debug.window_vad ?? [];
  const n = wf.length;
  const bucket = debug.window_bucket_secs || 0;
  const win = debug.window_secs || 0;
  if (n === 0 || bucket <= 0 || win <= 0) return [];
  const group = Math.max(1, Math.ceil(n / MAX_RAW_BARS));
  const bars: RawBar[] = [];
  for (let i = 0; i < n; i += group) {
    const end = Math.min(i + group, n);
    let peak = 0;
    let vad: number | null = null;
    for (let j = i; j < end; j++) {
      const p = wf[j];
      if (p > peak) peak = p;
      const v = debug.vad_failed ? undefined : vads[j];
      if (v !== undefined && (vad === null || v > vad)) vad = v;
    }
    bars.push({
      peak: Math.max(0, Math.min(1, peak)),
      vad,
      right: 1 - ((n - end) * bucket) / win,
      width: ((end - i) * bucket) / win,
    });
  }
  return bars;
};

/** VAD colouring of a raw bar: accent = VAD on, faint grey = VAD off, dim = in between. */
const rawBarClass = (vad: number | null, debug: DecodeDebugEvent) => {
  if (vad === null) return "unscored";
  if (vad >= debug.vad_threshold) return "speech";
  if (vad < debug.vad_neg_threshold) return "silence";
  return "dim";
};

/**
 * Raw input monitor: the last `window_secs` of raw microphone audio, scrolling
 * right to left (newest at the right edge). Bars are coloured by the VAD
 * decision for that frame, so it keeps moving in silence and shows when the
 * VAD is on (speech) or off (noise).
 */
const RawWindow: React.FC<{ debug: DecodeDebugEvent }> = ({ debug }) => {
  const now = rawNow(debug);
  const bars = rawBars(debug);
  const winSecs = debug.window_secs || 0;
  const winLabel = winSecs.toFixed(winSecs % 1 === 0 ? 0 : 1);
  return (
    <div className="dbg-raw" dir="ltr">
      <div className="dbg-raw-cap">
        <span className="dbg-raw-title">
          RAW INPUT · LAST {winLabel}s · VAD ON/OFF
        </span>
        <span className="dbg-grow" />
        <span className="dbg-raw-time">
          raw {fmtTime(debug.raw_recorded_secs)}
        </span>
        <span className={`dbg-raw-now ${now.cls}`}>{now.label}</span>
      </div>
      <div className="dbg-raw-track">
        {bars.map((b, i) => (
          <i
            key={i}
            className={`dbg-raw-b ${rawBarClass(b.vad, debug)}`}
            style={{
              left: `${(Math.max(0, b.right - b.width) * 100).toFixed(3)}%`,
              width: `${(Math.min(b.width, b.right) * 100).toFixed(3)}%`,
              height: `${Math.max(1, Math.sqrt(b.peak) * RAW_TRACK_H).toFixed(1)}px`,
            }}
          />
        ))}
        <span className="dbg-raw-now-tick" />
      </div>
    </div>
  );
};

interface DebugProgressProps {
  debug: DecodeDebugEvent;
  pendingHint: string;
}

/**
 * The recording timeline, DAW-style, on the speech-gated clock: a rescaled
 * time ruler, one track with chunk regions, the hatched pending tail, the
 * speech-only waveform, bright cut lines, the live playhead, a legend/status
 * row, and directly below it the raw-input sliding window monitor.
 * Always LTR so time runs left to right even in RTL locales.
 */
const DebugProgress: React.FC<DebugProgressProps> = ({
  debug,
  pendingHint,
}) => {
  const chunks = debug.chunks;
  const decoding = chunks.find((c) => c.state === "decoding");
  const span = niceSpan(debug.recorded_secs);
  const step = niceStep(span);
  const ticks: number[] = [];
  for (let t = 0; t <= span; t += step) ticks.push(t);

  const pendingStart = Math.max(
    0,
    Math.min(debug.cut_secs, debug.recorded_secs),
  );
  const pendingDur = Math.max(
    0,
    Math.min(debug.pending_secs, debug.recorded_secs - pendingStart),
  );
  const doneSecs = chunks.reduce(
    (sum, c) =>
      sum +
      (c.state === "done"
        ? Math.max(0, c.gated_end_secs - c.gated_start_secs)
        : 0),
    0,
  );
  const now = vadNow(debug);
  const pcts = vadPercents(debug);
  const bars = waveBars(debug);
  const waveW = clampPct(
    (debug.waveform ?? []).length * debug.bucket_secs,
    span,
  );
  const phPct = clampPct(debug.recorded_secs, span);
  const phRight = phPct > 78;

  return (
    <div className="dbg-tl" dir="ltr">
      <div className="dbg-ruler">
        {ticks.map((t) => {
          const p = clampPct(t, span);
          const align = p <= 0 ? "start" : p >= 90 ? "end" : "mid";
          return (
            <span
              key={t}
              className={`dbg-tick ${align}`}
              style={{ left: `${p}%` }}
            >
              {fmtTime(Math.round(t))}
            </span>
          );
        })}
      </div>

      <div className="dbg-track">
        {ticks.map((t) => (
          <span
            key={`g-${t}`}
            className="dbg-grid"
            style={{ left: `${clampPct(t, span)}%` }}
          />
        ))}

        {chunks.map((c) => (
          <div
            key={`r-${c.index}`}
            className={`dbg-reg ${c.state}`}
            style={{
              left: pct(c.gated_start_secs, span),
              width: pct(
                Math.max(0, c.gated_end_secs - c.gated_start_secs),
                span,
              ),
            }}
            title={chunkTitle(c)}
          />
        ))}
        {pendingDur > 0.005 && (
          <div
            className={`dbg-reg pending${debug.vad_failed ? " vad-failed" : ""}`}
            style={{
              left: pct(pendingStart, span),
              width: pct(pendingDur, span),
            }}
            title={`pending ${fmtSecs(pendingDur)} (${fmtSecs(pendingStart)}–${fmtSecs(debug.recorded_secs)}) — ${pendingHint}`}
          />
        )}

        {bars.length > 0 && (
          <div className="dbg-wave" style={{ width: `${waveW}%` }}>
            {bars.map((peak, i) => (
              <i
                key={i}
                className="dbg-wb speech"
                style={{
                  height: `${Math.max(1, Math.sqrt(peak) * TRACK_H).toFixed(1)}px`,
                }}
              />
            ))}
          </div>
        )}

        {chunks.map((c) =>
          (c.gated_end_secs - c.gated_start_secs) / span > 0.06 ? (
            <span
              key={`l-${c.index}`}
              className={`dbg-reg-lbl ${c.state}`}
              style={{ left: pct(c.gated_start_secs, span) }}
            >
              #{c.index}
            </span>
          ) : null,
        )}

        {chunks.map((c) => (
          <span
            key={`cut-${c.index}`}
            className="dbg-cut"
            style={{ left: pct(c.gated_end_secs, span) }}
          />
        ))}

        <span
          className={`dbg-ph${phRight ? " right" : ""}`}
          style={{ left: `${phPct}%` }}
        >
          <span className="dbg-ph-lbl">
            {fmtTimeTenths(debug.recorded_secs)}
          </span>
        </span>
      </div>

      <div className="dbg-legend">
        <span className="dbg-leg">
          <i className="dbg-leg-sw done" />
          done {fmtSecs(doneSecs)}
        </span>
        {decoding && (
          <span className="dbg-leg dbg-leg-decoding">
            <i className="dbg-leg-sw decoding" />#{decoding.index}{" "}
            {fmtSecs(decoding.gated_end_secs - decoding.gated_start_secs)}
          </span>
        )}
        <span className="dbg-leg">
          <i
            className={`dbg-leg-sw pending${debug.vad_failed ? " vad-failed" : ""}`}
          />
          pending {fmtSecs(pendingDur)}
        </span>
        <span className="dbg-leg dbg-leg-vad">
          VAD speech {pcts.speech}% · silence {pcts.silence}% · pauses{" "}
          {debug.pause_count} · last {fmtSecs2(debug.last_pause_secs)}
        </span>
        <span className={`dbg-leg-now ${now.cls}`}>{now.label}</span>
      </div>
    </div>
  );
};

/** Same shape as the timeline block, without a recording yet. */
const DebugProgressPlaceholder: React.FC<{ label: string }> = ({ label }) => (
  <div className="dbg-tl placeholder" dir="ltr">
    <div className="dbg-ruler">
      <span className="dbg-tick start">0:00</span>
      <span className="dbg-tick end">0:00</span>
    </div>
    <div className="dbg-track" />
    <div className="dbg-legend">
      <span className="dbg-leg dbg-leg-idle">{label}</span>
    </div>
  </div>
);

/**
 * Debug overlay: what the live decoder chose, the DAW-style recording
 * timeline (ruler, chunk regions, cut lines, VAD-coloured waveform,
 * playhead), the chunking thresholds, and each chunk's state and timing.
 * Rendered only when `overlay_style` is `debug`.
 */
const DebugOverlay: React.FC<DebugOverlayProps> = ({
  debug,
  levels,
  captureReady,
  visible,
  position,
  direction,
  cancelLabel,
  onCancel,
}) => {
  const mode = debug?.mode ?? "waiting";
  const chunks = debug?.chunks ?? [];
  const decoding = chunks.find((c) => c.state === "decoding");
  const now = debug ? vadNow(debug) : null;
  const pcts = debug ? vadPercents(debug) : null;

  let pendingHint = "";
  if (debug) {
    if (debug.vad_failed) {
      pendingHint = "VAD failed — the rest is decoded as one piece";
    } else if (debug.pending_secs < debug.min_chunk_secs) {
      pendingHint = `chunk ${fmtSecs(debug.pending_secs)} — cuts at a pause once it reaches min ${fmtSecs(debug.min_chunk_secs)} (or hard cut at max ${fmtSecs(debug.max_chunk_secs)})`;
    } else if (debug.vad_state === "silence") {
      pendingHint = `in a pause (${fmtSecs2(debug.current_gap_secs)}): cuts as soon as the pause is confirmed (≥ ${debug.min_silence_ms.toFixed(0)}ms silence)`;
    } else if (debug.vad_state === "speech") {
      pendingHint = `speaking: cuts at the next pause (≥ ${debug.min_silence_ms.toFixed(0)}ms silence); hard cut at max ${fmtSecs(debug.max_chunk_secs)}`;
    } else {
      pendingHint = "waiting for audio";
    }
  }

  return (
    <div
      dir={direction}
      className={`ov-stage ${position} ov-fade ${visible ? "show" : ""}`}
    >
      <div className="dbg">
        <div className="dbg-head">
          <span className={`sdot ${captureReady ? "ready" : "arming"}`} />
          <span className="dbg-title">LIVE DECODE DEBUG</span>
          <span className={`dbg-mode dbg-mode-${mode}`}>
            {mode.toUpperCase()}
          </span>
          <div className={`swave ${captureReady ? "ready" : "arming"}`}>
            {levels.map((v, i) => (
              <i
                key={i}
                style={{
                  height: `${Math.max(3, Math.min(14, 3 + Math.pow(v, 0.7) * 11))}px`,
                }}
              />
            ))}
          </div>
          <span className="dbg-grow" />
          {debug && (
            <>
              <span className="dbg-model">{debug.model_id || "no model"}</span>
              {debug.arch && <span className="dbg-chip">{debug.arch}</span>}
              {debug.variant && (
                <span className="dbg-chip">{debug.variant}</span>
              )}
              {debug.backend && (
                <span className="dbg-chip">
                  {debug.backend}
                  {debug.device ? ` · ${debug.device}` : ""}
                </span>
              )}
            </>
          )}
          <button
            className="sx dbg-x"
            aria-label={cancelLabel}
            onClick={onCancel}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path
                d="M4 4 L12 12 M12 4 L4 12"
                stroke="currentColor"
                strokeWidth="1.6"
                strokeLinecap="round"
              />
            </svg>
          </button>
        </div>

        {!debug && (
          <>
            <DebugProgressPlaceholder label="no audio yet" />
            <div className="dbg-note">waiting for the decode plan…</div>
          </>
        )}

        {debug && (
          <div className="dbg-body">
            <div className="dbg-reason">{debug.reason}</div>

            {mode === "waiting" && (
              <>
                <DebugProgressPlaceholder label="no audio yet" />
                <div className="dbg-note">
                  Waiting for the model / engine to report its capabilities…
                </div>
              </>
            )}

            {mode === "none" && (
              <div className="dbg-note">
                NO LIVE DECODE — nothing is transcribed while you speak. The
                whole recording is decoded in one batch run after you stop.
                (Chunking only happens in batch when long_form_chunking is ON
                and the model is neither streaming nor long_form.)
              </div>
            )}

            {mode === "stream" && debug.stream && (
              <div className="dbg-section">
                <div className="dbg-row">
                  <span className="dbg-k">STREAM</span>
                  <span>
                    feeds {debug.stream.feeds} · text updates{" "}
                    {debug.stream.updates} · streamed{" "}
                    {fmtSecs(debug.stream.streamed_secs)} · compute{" "}
                    {fmtMs(debug.stream.compute_secs * 1000)} (
                    {debug.stream.realtime_factor.toFixed(1)}x RT)
                  </span>
                </div>
                <div className="dbg-row">
                  <span className="dbg-k" />
                  <span>
                    buffered {debug.stream.buffered_ms}ms · audio committed{" "}
                    {debug.stream.audio_committed_ms}ms · revision{" "}
                    {debug.stream.revision}
                  </span>
                </div>
                <div className="dbg-hint">
                  streaming model: decoded continuously while you speak — no
                  chunking is used on this path.
                </div>
              </div>
            )}

            {mode === "chunked" && (
              <>
                <DebugProgress debug={debug} pendingHint={pendingHint} />
                <RawWindow debug={debug} />

                <div className="dbg-section">
                  <div className="dbg-row">
                    <span className="dbg-k">THRESHOLDS</span>
                    <span>
                      target {fmtSecs(debug.target_secs)} · max{" "}
                      {fmtSecs(debug.max_chunk_secs)} · min{" "}
                      {fmtSecs(debug.min_chunk_secs)} · cuts at the first
                      confirmed pause once ≥ min (a long pause cuts earlier);
                      no pause → hard cut at max{" "}
                      {fmtSecs(debug.cut_threshold_secs)}
                    </span>
                  </div>
                  <div className="dbg-row">
                    <span className="dbg-k">VAD</span>
                    <span>
                      now:{" "}
                      <span className={`dbg-vad-now ${now?.cls ?? "idle"}`}>
                        {now?.label ?? "waiting for audio"}
                      </span>{" "}
                      · speech {fmtSecs(debug.speech_secs)} ({pcts?.speech ?? 0}
                      %) · silence {fmtSecs(debug.silence_secs)} · pauses{" "}
                      {debug.pause_count} (last{" "}
                      {fmtSecs2(debug.last_pause_secs)})
                      <span className="dbg-sub">
                        ≥ {debug.vad_threshold.toFixed(2)} speech / &lt;{" "}
                        {debug.vad_neg_threshold.toFixed(2)} silence · speech ≥{" "}
                        {debug.min_speech_ms.toFixed(0)}ms · silence ≥{" "}
                        {debug.min_silence_ms.toFixed(0)}ms · pad{" "}
                        {debug.speech_pad_ms.toFixed(0)}ms · backend{" "}
                        {debug.vad_backend || "?"}
                      </span>
                    </span>
                  </div>
                  <div className="dbg-row">
                    <span className="dbg-k">AUDIO</span>
                    <span>
                      recorded (speech) {fmtSecs(debug.recorded_secs)} · raw{" "}
                      {fmtSecs(debug.raw_recorded_secs)} · cut{" "}
                      {fmtSecs(debug.cut_secs)} · pending{" "}
                      {fmtSecs(debug.pending_secs)} · VAD{" "}
                      {debug.vad_failed
                        ? "FAILED"
                        : debug.vad_loaded
                          ? "loaded"
                          : "not loaded yet"}
                    </span>
                  </div>
                  <div className="dbg-row">
                    <span className="dbg-k">PARALLEL</span>
                    <span className={decoding ? "dbg-busy" : undefined}>
                      NO — one worker decodes chunks one at a time
                      {decoding
                        ? ` · worker busy with #${decoding.index}: incoming audio queues, it is not decoded in parallel`
                        : " · while a chunk decodes, new audio waits in the queue"}
                    </span>
                  </div>
                </div>

                <div className="dbg-chunks">
                  {chunks.length === 0 && (
                    <div className="dbg-empty">
                      no chunks cut yet — the first cut lands at a pause once
                      the chunk reaches min {fmtSecs(debug.min_chunk_secs)}
                    </div>
                  )}
                  {chunks.map((c) => (
                    <div key={c.index} className={`dbg-chunk ${c.state}`}>
                      <span className="dbg-cidx">#{c.index}</span>
                      <span className="dbg-crange">
                        {fmtSecs(c.gated_start_secs)} –{" "}
                        {fmtSecs(c.gated_end_secs)}
                      </span>
                      <span className="dbg-cdur">
                        (
                        {fmtSecs(
                          Math.max(0, c.gated_end_secs - c.gated_start_secs),
                        )}
                        )
                      </span>
                      <span className={`dbg-cstate ${c.state}`}>
                        {c.state === "decoding"
                          ? "DECODING…"
                          : c.state.toUpperCase()}
                      </span>
                      <span className="dbg-cmeta">
                        {c.state === "done" &&
                          `${c.elapsed_ms ?? 0}ms · ${(
                            c.realtime_factor ?? 0
                          ).toFixed(1)}x RT · ${c.chars ?? 0} chars`}
                        {c.state === "failed" && (c.error ?? "failed")}
                        {c.state === "decoding" && "worker busy…"}
                      </span>
                    </div>
                  ))}
                  <div className="dbg-chunk pending">
                    <span className="dbg-cidx">…</span>
                    <span className="dbg-crange">
                      {fmtSecs(debug.cut_secs)} – {fmtSecs(debug.recorded_secs)}
                    </span>
                    <span className="dbg-cdur">
                      ({fmtSecs(debug.pending_secs)})
                    </span>
                    <span className="dbg-cstate">PENDING</span>
                    <span className="dbg-cmeta">{pendingHint}</span>
                  </div>
                </div>
              </>
            )}
          </div>
        )}
      </div>
    </div>
  );
};

export default DebugOverlay;
