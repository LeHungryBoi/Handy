import React, { useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import type {
  ChunkDebugInfo,
  DecodeDebugEvent,
  StreamTextEvent,
} from "@/bindings";

interface DebugOverlayProps {
  debug: DecodeDebugEvent | null;
  streamText: StreamTextEvent;
  levels: number[];
  captureReady: boolean;
  visible: boolean;
  position: "top" | "bottom";
  direction: "ltr" | "rtl";
  cancelLabel: string;
  onCancel: () => void;
  /** `minimal` keeps only the two timelines + decode bars; default `detailed`. */
  variant?: "detailed" | "minimal";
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
  if (c.text) return `${range}\n${c.text}`;
  return `${range}…`;
};

/**
 * Live transcript preview card: finished chunks' text (or native streaming
 * committed + tentative text) with a stick-to-bottom scroller that lets go
 * when the user scrolls up to read earlier lines.
 */
const PreviewTextBox: React.FC<{
  label: string;
  committed: string;
  tentative?: string;
  finalizing?: boolean;
  finalizingText?: string;
  showCaret?: boolean;
  hint: string;
  meta?: string;
}> = ({
  label,
  committed,
  tentative = "",
  finalizing = false,
  finalizingText,
  showCaret = true,
  hint,
  meta,
}) => {
  const scrollRef = useRef<HTMLDivElement>(null);
  const pinnedRef = useRef(true);
  const hasText = committed.length > 0 || tentative.length > 0;

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (el && pinnedRef.current) el.scrollTop = el.scrollHeight;
  }, [committed, tentative]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    pinnedRef.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 16;
  };

  return (
    <div className={`dbg-preview${hasText ? " has-text" : ""}`}>
      <div className="dbg-preview-cap" dir="ltr">
        <span className="dbg-preview-title">{label}</span>
        {meta && <span className="dbg-preview-meta">{meta}</span>}
        <span className="dbg-grow" />
        {finalizing && hasText && finalizingText && (
          <span className="dbg-preview-meta">{finalizingText}</span>
        )}
      </div>
      <div
        className="dbg-preview-scroll"
        ref={scrollRef}
        onScroll={handleScroll}
        dir="ltr"
      >
        {hasText ? (
          <p className="dbg-preview-p" dir="auto">
            <span className="dbg-preview-committed">{committed}</span>
            {committed && tentative ? " " : ""}
            <span className="dbg-preview-tentative">{tentative}</span>
            {!finalizing && showCaret && <span className="scaret" />}
          </p>
        ) : (
          <span className="dbg-preview-empty" dir="auto">
            {hint}
          </span>
        )}
      </div>
    </div>
  );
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
/** Smallest visible span in seconds. */
const MIN_SPAN = 15;
const TICK_STEPS = [
  1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400,
];

/**
 * Visible span: ~20% headroom over the recording, rounded up to 5s (min 15s).
 * Grows only when the playhead approaches the right edge, so the timeline
 * never shows a large empty gap ahead of the recording.
 */
const niceSpan = (recorded: number) => {
  const need = Math.max(recorded * 1.2, MIN_SPAN);
  return Math.ceil(need / 5) * 5;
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
const RawWindow: React.FC<{ debug: DecodeDebugEvent; minimal?: boolean }> = ({
  debug,
  minimal = false,
}) => {
  const bars = rawBars(debug);
  return (
    <div className="dbg-raw" dir="ltr">
      {!minimal && (
        <div className="dbg-raw-cap">
          <span className="dbg-raw-title">
            RAW INPUT · LAST {(debug.window_secs || 0).toFixed(0)}S · VAD ON/OFF
          </span>
          <span className="dbg-grow" />
          <span className="dbg-raw-time">
            raw {fmtTime(debug.raw_recorded_secs)}
          </span>
          <span className={`dbg-raw-now ${rawNow(debug).cls}`}>
            {rawNow(debug).label}
          </span>
        </div>
      )}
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
  variant?: "detailed" | "minimal";
}

/**
 * The recording timeline, DAW-style, on the speech-gated clock: a rescaled
 * time ruler, one track with chunk regions, the hatched pending tail, the
 * speech-only waveform, bright cut lines, the live playhead, a legend/status
 * row (detailed only), and in minimal a per-chunk decode-time bar row.
 * Always LTR so time runs left to right even in RTL locales.
 */
const DebugProgress: React.FC<DebugProgressProps> = ({
  debug,
  pendingHint,
  variant = "detailed",
}) => {
  const minimal = variant === "minimal";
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

      {minimal && (
        <div className="dbg-decode">
          {chunks
            .filter((c) => c.state !== "planned")
            .map((c) => {
              const dur = Math.max(0, c.gated_end_secs - c.gated_start_secs);
              // Decode cost as a fraction of the chunk's own width: a bar that
              // reaches the chunk's right edge = exactly real-time; shorter =
              // faster than real-time. Titles carry the exact numbers.
              const ratio =
                dur > 0 ? Math.min(1, (c.elapsed_ms ?? 0) / 1000 / dur) : 0;
              return (
                <div
                  key={`d-${c.index}`}
                  className={`dbg-dbar ${c.state}`}
                  style={{
                    left: pct(c.gated_start_secs, span),
                    width: pct(Math.max(0.004, dur * ratio), span),
                  }}
                  title={chunkTitle(c)}
                />
              );
            })}
        </div>
      )}

      {!minimal && (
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
      )}
    </div>
  );
};

/** Same shape as the timeline block, without a recording yet. */
const DebugProgressPlaceholder: React.FC<{
  label: string;
  variant?: "detailed" | "minimal";
}> = ({ label, variant = "detailed" }) => (
  <div className="dbg-tl placeholder" dir="ltr">
    <div className="dbg-ruler">
      <span className="dbg-tick start">0:00</span>
      <span className="dbg-tick end">0:00</span>
    </div>
    <div className="dbg-track" />
    {variant !== "minimal" && (
      <div className="dbg-legend">
        <span className="dbg-leg dbg-leg-idle">{label}</span>
      </div>
    )}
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
  streamText,
  levels,
  captureReady,
  visible,
  position,
  direction,
  cancelLabel,
  onCancel,
  variant = "detailed",
}) => {
  const { t } = useTranslation();
  const minimal = variant === "minimal";
  const loadingText = t("overlay.loadingModel");
  const mode = debug?.mode ?? "waiting";
  const chunks = debug?.chunks ?? [];
  const decoding = chunks.find((c) => c.state === "decoding");
  const now = debug ? vadNow(debug) : null;
  const pcts = debug ? vadPercents(debug) : null;

  let pendingHint = "";
  if (debug) {
    if (mode === "none") {
      pendingHint =
        debug.stage === "finalizing"
          ? "transcribing batch…"
          : "batch after stop — cut preview, decoded together on release";
    } else if (debug.vad_failed) {
      pendingHint = "VAD failed — the rest is decoded as one piece";
    } else if (debug.pending_secs < debug.min_chunk_secs) {
      pendingHint = `chunk ${fmtSecs(debug.pending_secs)} — cuts at a pause ≥ ${fmtSecs2(debug.pause_secs)} once it reaches min ${fmtSecs(debug.min_chunk_secs)} (or hard cut at max ${fmtSecs(debug.max_chunk_secs)})`;
    } else if (debug.vad_state === "silence") {
      pendingHint = `in a pause (${fmtSecs2(debug.current_gap_secs)}): cuts once the pause reaches ${fmtSecs2(debug.pause_secs)}`;
    } else if (debug.vad_state === "speech") {
      pendingHint = `speaking: cuts at the next pause of ≥ ${fmtSecs2(debug.pause_secs)}; hard cut at max ${fmtSecs(debug.max_chunk_secs)}`;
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
          <span className="dbg-title">
            {minimal ? "LIVE DECODE" : "LIVE DECODE DEBUG"}
          </span>
          {!minimal && (
            <span className={`dbg-mode dbg-mode-${mode}`}>
              {mode.toUpperCase()}
            </span>
          )}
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
            <DebugProgressPlaceholder label="no audio yet" variant={variant} />
            {!minimal && (
              <div className="dbg-note">waiting for the decode plan…</div>
            )}
          </>
        )}

        {debug && (
          <div className="dbg-body">
            {!minimal && <div className="dbg-reason">{debug.reason}</div>}

            {mode === "waiting" && (
              <>
                <div className="dbg-loading">
                  <span className="sspinner" />
                  <span>{loadingText}</span>
                </div>
                <DebugProgressPlaceholder
                  label={loadingText}
                  variant={variant}
                />
                <RawWindow debug={debug} minimal={minimal} />
              </>
            )}

            {mode === "stream" && debug.stream && minimal && (
              <div className="dbg-row">
                <span className="dbg-k">STREAM</span>
                <span>
                  {fmtSecs(debug.stream.streamed_secs)} ·{" "}
                  {debug.stream.realtime_factor.toFixed(1)}x RT
                </span>
              </div>
            )}

            {mode === "stream" && debug.stream && !minimal && (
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

            {mode === "stream" && (
              <PreviewTextBox
                label="STREAM PREVIEW"
                committed={streamText.committed}
                tentative={streamText.tentative}
                finalizing={debug.stage !== "recording"}
                finalizingText="finishing…"
                hint="streaming model: text appears here continuously as you speak…"
              />
            )}

            {(mode === "chunked" || mode === "none") && (
              <>
                <DebugProgress
                  debug={debug}
                  pendingHint={pendingHint}
                  variant={variant}
                />
                <RawWindow debug={debug} minimal={minimal} />

                {mode === "chunked" && (
                  <PreviewTextBox
                    label="CHUNK PREVIEW"
                    committed={debug.preview_text}
                    finalizing={debug.stage !== "recording"}
                    finalizingText="finishing tail…"
                    meta={
                      chunks.some((c) => c.state === "done")
                        ? `${chunks.filter((c) => c.state === "done").length} chunks`
                        : undefined
                    }
                    hint={`text from finished chunks appears here (cut tail decodes on release) · ${debug.cut_secs.toFixed(1)}s cut so far`}
                  />
                )}

                {mode === "none" &&
                  (debug.stage === "finalizing" ? (
                    <div className="dbg-loading">
                      <span className="sspinner" />
                      <span>{t("overlay.transcribing")}</span>
                    </div>
                  ) : (
                    <div className="dbg-status">
                      {minimal
                        ? "batch after stop · live segment preview"
                        : "NO LIVE DECODE — batch transcription runs after you stop. Both timelines above are live; segment cuts are a preview of how the audio is split."}
                    </div>
                  ))}

                {!minimal && (
                  <>
                    <div className="dbg-section">
                      <div className="dbg-row">
                        <span className="dbg-k">THRESHOLDS</span>
                        <span>
                          pause {fmtSecs2(debug.pause_secs)} · max{" "}
                          {fmtSecs(debug.max_chunk_secs)} · min{" "}
                          {fmtSecs(debug.min_chunk_secs)} · target{" "}
                          {fmtSecs(debug.target_secs)} · cuts at a pause ≥{" "}
                          {fmtSecs2(debug.pause_secs)} once ≥ min; no such pause
                          → hard cut at max {fmtSecs(debug.cut_threshold_secs)}
                        </span>
                      </div>
                      <div className="dbg-row">
                        <span className="dbg-k">VAD</span>
                        <span>
                          now:{" "}
                          <span className={`dbg-vad-now ${now?.cls ?? "idle"}`}>
                            {now?.label ?? "waiting for audio"}
                          </span>{" "}
                          · speech {fmtSecs(debug.speech_secs)} (
                          {pcts?.speech ?? 0}
                          %) · silence {fmtSecs(debug.silence_secs)} · pauses{" "}
                          {debug.pause_count} (last{" "}
                          {fmtSecs2(debug.last_pause_secs)})
                          <span className="dbg-sub">
                            ≥ {debug.vad_threshold.toFixed(2)} speech / &lt;{" "}
                            {debug.vad_neg_threshold.toFixed(2)} silence ·
                            speech ≥ {debug.min_speech_ms.toFixed(0)}ms ·
                            silence ≥ {debug.min_silence_ms.toFixed(0)}ms · pad{" "}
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
                        <span className="dbg-k">DECODE</span>
                        {mode === "none" ? (
                          <span>
                            batch after stop — nothing is sent to the model
                            while recording
                          </span>
                        ) : (
                          <span className={decoding ? "dbg-busy" : undefined}>
                            NO — one worker decodes chunks one at a time
                            {decoding
                              ? ` · worker busy with #${decoding.index}: incoming audio queues, it is not decoded in parallel`
                              : " · while a chunk decodes, new audio waits in the queue"}
                          </span>
                        )}
                      </div>
                    </div>

                    <div className="dbg-chunks">
                      {chunks.length === 0 && (
                        <div className="dbg-empty">
                          no chunks cut yet — the first cut lands at a pause of
                          ≥ {fmtSecs2(debug.pause_secs)} once the chunk reaches
                          min {fmtSecs(debug.min_chunk_secs)}
                        </div>
                      )}
                      {chunks.map((c) => (
                        <div
                          key={c.index}
                          className={`dbg-chunk ${c.state}`}
                          title={c.text ?? undefined}
                        >
                          <span className="dbg-cidx">#{c.index}</span>
                          <span className="dbg-crange">
                            {fmtSecs(c.gated_start_secs)} –{" "}
                            {fmtSecs(c.gated_end_secs)}
                          </span>
                          <span className="dbg-cdur">
                            (
                            {fmtSecs(
                              Math.max(
                                0,
                                c.gated_end_secs - c.gated_start_secs,
                              ),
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
                            {c.state === "planned" && "segment cut preview"}
                          </span>
                        </div>
                      ))}
                      <div className="dbg-chunk pending">
                        <span className="dbg-cidx">…</span>
                        <span className="dbg-crange">
                          {fmtSecs(debug.cut_secs)} –{" "}
                          {fmtSecs(debug.recorded_secs)}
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
              </>
            )}
          </div>
        )}
      </div>
    </div>
  );
};

export default DebugOverlay;
