# Fork Maintenance — LeHungryBoi/Handy

This fork tracks upstream [cjpais/Handy](https://github.com/cjpais/Handy) and carries a
small, focused set of local features (debug overlay, eager live chunking, headless
benchmark CLI, per-commit Windows CI builds). Keep this file up to date: it is the
first thing a future agent should read after `AGENTS.md`.

## Rules for fork changes

- Work on `debug-overlay` only. `main` stays a pristine mirror of `upstream/main` so
  upstream can be pulled and rebuilt independently.
- Prefer new files (`debug.rs`, `bench.rs`, `DebugOverlay.tsx`, `commit-build.yml`,
  this file) over rewrites of upstream files; upstream files should get only small,
  clearly marked hooks.
- Use conventional commits, commit completed work on `debug-overlay`; do not push or
  force-push unless the user asks (the GitHub workflow requires pushing
  `debug-overlay` for builds).
- Every fork change must be recorded here (what, why, files, commit). Reverted
  experiments go on side branches, not silently into the ledger.
- Never edit `main` to add fork files (this would break fast-forward pulls from
  upstream).

## Branches and remotes

| Ref                           | Meaning                                                                                                                                                                                                                               |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `upstream`                    | `https://github.com/cjpais/handy`                                                                                                                                                                                                     |
| `origin`                      | `https://github.com/LeHungryBoi/Handy` (fork)                                                                                                                                                                                         |
| `main`                        | Clean mirror of `upstream/main`; fork baseline is `cbde284e`                                                                                                                                                                          |
| `debug-overlay`               | Active development branch; 29 fork commits on top of `cbde284e`; pushed to `origin/debug-overlay` (commits after `615abafb` may be local-only until pushed)                                                                           |
| `cold-load-fix` (on `origin`) | Reference branch holding `61c3282f` ("keep live timelines up across model load and batch-only models"). That change was reverted from `debug-overlay`, then re-applied as `9feec631`; the branch is now redundant and can be deleted. |

## Fork commits on `debug-overlay` (newest first)

Baseline: `cbde284e` = `upstream/main` at fork point.

| Commit      | Subject                                                                                | What it does / why                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | Main files                                                                                                                                                                                                                                                                                                                                                                              |
| ----------- | -------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ef1fad10` (merged `c6a9564a`) | `feat(live): add chunk overlap context and chunking strategy presets` | Implements the overlap experiments in the live chunked path and the UI: `live_chunk_overlap_prev_secs` / `live_chunk_overlap_next_secs` (0..=3 s, default 0; `AppSettings::live_chunk_overlap() -> OverlapSpec`, commands `change_live_chunk_overlap_{prev,next}_setting`); new `overlap.rs` with `OverlapAssembler` (prev tail + next lookahead, release clamp to the last chunk so dropped trailing silence is never appended), `core_text` preview and `stitch_transcripts` (word-timestamp assignment to each chunk's core span, text suffix/prefix fallback); `ChunkedDecode` takes `ChunkSettings { profile, overlap }`, decodes overlapped inputs in order and returns `ChunkSpans`; `join_chunked` stitches overlapped runs; batch `decode_clip` stays overlap-free; defaults unchanged (overlap 0, existing behavior identical). UI: "Chunking Strategy" dropdown (Accuracy First default, Balanced + Context Before, Fast + Context Both Sides, Fastest, Custom) derived from current values + two overlap sliders with hover tooltips; i18n in all 29 locales. Harness: `--bench-corpus` / `--bench-vad-only` / `--overlap-prev/--next` / `--bench-live-native` (real `ChunkedDecode` path matches the simulation byte-for-byte). Report: `docs/chunk-overlap-experiments.md`. Full-corpus (195 recordings): Accuracy 0.81 % WER / release 0.65 s; Balanced+prev1 2.23 % / 0.42 s; Fast+both1 2.12 % / 0.44 s; Fastest 2.51 % / 0.39 s. | `src-tauri/src/managers/transcription/{overlap.rs (new),chunked.rs,live.rs,bench.rs}`, `src-tauri/src/managers/transcription.rs`, `src-tauri/src/{settings.rs,shortcut/mod.rs,cli.rs,lib.rs}`, `src/components/settings/ChunkTiming.tsx`, `src/stores/settingsStore.ts`, `src/bindings.ts`, `src/i18n/locales/*/translation.json`, `docs/chunk-overlap-experiments.md`, `FORK_MAINTENANCE.md` |
| this commit | `fix(pasteboard): prevent Shift+V from switching Windows IME language` | Two independent root causes made `shift+v` flip Microsoft Pinyin between Chinese and English: (1) `show_pasteboard_on_main` called `window.set_focus()` while Shift was still held; tao's `force_window_active` fallback injects a VK_LMENU (`0xA4`) Alt tap, which combined with the held Shift is Windows' **Alt+Shift input-language hotkey** (key monitor + isolated harness: Shift+injectedAlt → ENG); (2) moving focus to a Handy Tauri/WebView window and back reset the previous app's Pinyin conversion mode (EN → ZH) in a TSF harness. Additionally, handy-keys' `WH_KEYBOARD_LL` hook swallowed V while letting Shift through, so the IME saw a lone Shift press+release (bare swallow-V harness toggles 中/英; native Shift+V and `RegisterHotKey(Shift,V)` do not). Fix: Windows picker is created with `focusable(false)` (`WS_EX_NOACTIVATE`), shown with plain `window.show()` and never calls `set_focus`, keeping foreground focus, IME language/mode and input on the user's app; while visible `picker_capture` registers only ↑/↓/Enter/Esc with `RegisterHotKey` (no LL-hook routing) and forwards `pasteboard-key` events to `Pasteboard.tsx` (window `keydown` stays for non-Windows), and polls outside left clicks / foreground changes to hide; vendored handy-keys `MENU_MODIFIERS` now includes `SHIFT`/`CTRL` so swallowed Shift/Ctrl hotkey keys inject the inert VK `0xE8` mask once per hold (`menu_mask_defuses_lone_shift_and_ctrl_ime_switches`). Cargo adds `Win32_UI_Input_KeyboardAndMouse`. Verified on Edge TSF: picker `WS_EX_NOACTIVATE`, foreground stays Edge, mode preserved (EN/ZH) across open, Esc, Shift+V toggle, outside click, close-button click, 3 cycles; key monitor shows only Shift/V/`0xE8`, no `0xA4`; `cargo test --lib pasteboard` 10/10. | `src-tauri/vendor/handy-keys/src/platform/windows/listener.rs`, `src-tauri/src/pasteboard.rs`, `src/pasteboard/Pasteboard.tsx`, `src-tauri/Cargo.toml`, `FORK_MAINTENANCE.md` |
| `334136ed` | `fix(shortcut): measure hold to first release; wait for real release before pasting` | Follow-up to `5bbf51b0`: (1) measuring the hold-or-toggle tap-vs-hold duration to the final key-up made a normal tap with a staggered release (Alt up then Ctrl up) exceed the 300 ms threshold and stop the recording right after starting; the vendored `handy-keys` manager now records the first partial-release instant in `HotkeyEvent.first_released_at` (carried through `handle_shortcut_event` → `TranscriptionCoordinator::send_input` → `InputEvent.first_released_at`) and `finish_hold` measures `held` to that instant, while the stop still fires on the full release. (2) The paste gate's 2 s fallback fired while a key was still held (text appeared on press); `KEY_RELEASE_WAIT_TIMEOUT` is now 30 s, a lost-key-up safety net only — the gate opens on the real full release. | `src-tauri/vendor/handy-keys/src/{manager.rs,types/hotkey.rs}`, `src-tauri/src/shortcut/{handler.rs,handy_keys.rs,tauri_impl.rs}`, `src-tauri/src/{transcription_coordinator.rs,actions.rs}`, `FORK_MAINTENANCE.md` |
| `5bbf51b0` | `fix(shortcut): release modifier-only chords fully; paste toggle-stops on release` | Modifier-only hotkeys (e.g. `ctrl_left+alt_left`) fired `Released` on the first modifier that came up (`handy-keys` `ManagerState`): lifting Ctrl while Alt was still held ended hold-mode recording and pasted with Alt down (the IDE saw Alt+V and fired its own voice dictation), and the paste's injected Ctrl re-armed the hotkey as a new empty recording session. Fixed by vendoring `handy-keys 0.3.5` into `src-tauri/vendor/handy-keys` (`[patch.crates-io]` in `src-tauri/Cargo.toml`) and changing modifier-only release to wait until **none** of the chord's modifiers remain held (keyed hotkeys unchanged; new manager tests). Added `KeyReleaseGate` in `transcription_coordinator.rs`: a press-triggered stop (toggle, or a locked hold-or-toggle session) sets `Effect::Stop { hold_output: true }` and closes the gate before the pipeline starts; the same binding's release (including a late release after the pipeline drained) emits `Effect::ReleaseOutput` and opens it; external triggers (CLI/signal) never hold, cancel/new start open it. `actions.rs` paste thread waits on `wait_for_key_release` (2 s timeout fallback) before `utils::paste` and re-checks cancellation, so the paste chord is injected only after the hotkey is released. | `src-tauri/vendor/handy-keys/**` (new), `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/src/transcription_coordinator.rs`, `src-tauri/src/actions.rs`, `FORK_MAINTENANCE.md` |
| `70fb3d6c` | `feat(overlay): show live text preview in debug overlay` | Debug and DebugMinimal overlay cards now show a live text preview box below the timelines (and below STREAM stats in stream mode): in `chunked` mode it joins decoded `done` chunks via `chunking::join_transcripts` (same CJK/Latin spacing as final text), converted per chunk through `PreviewScript` so Simplified/Traditional matches the paste; text updates on release as the tail chunk finishes. In `stream` mode it renders the existing `streamText` (`committed` bright + `tentative` muted, blinking caret while recording). Auto-scrolls to newest unless user scrolls up (>16px from bottom); compact placeholder until first text arrives; internal max-height 72px (~4 lines) fits inside existing window heights (no `overlay.rs` size change). `ChunkDebugInfo` gains `text: Option<String>` (also used as tooltip on detailed chunk rows and `chunkTitle`), `DecodeDebugEvent` gains `preview_text: String`; `DebugReporter::chunk_done` takes `text: &str`. `bindings.ts` updated by hand. Verified: tsc+vite build, color-fallback check, `cargo fmt --check`, `cargo check --lib`, 20 chunking tests pass, no new eslint errors (45 pre-existing literal-string errors in `DebugOverlay.tsx` unchanged). | `src-tauri/src/managers/transcription/{debug,chunked}.rs`, `src/overlay/{DebugOverlay.tsx,RecordingOverlay.tsx,RecordingOverlay.css}`, `src/bindings.ts`, `FORK_MAINTENANCE.md` |
| `cfd2c678` | `feat(paste): add default Stealth paste method and unify pasteboard output routing` | New `PasteMethod::Stealth` (`stealth`) is the default on Windows/macOS (Linux keeps `ShiftInsert` because `paste_tx` has no Linux backend) and sits first in Advanced → Output → Paste Method. `Stealth` routes through `paste_tx` delayed rendering + `ExcludeClipboardContentFromMonitorProcessing` / `CanIncludeInClipboardHistory=0` / `CanUploadToCloudClipboard=0` markers: text is never in `Win+V` history or cloud clipboard, materializes only on target `GetClipboardData`, and restores the full-format snapshot once target reads go quiet (`auto_submit` and `clipboard_handling` handled by `paste_tx`; `CopyToClipboard` still explicitly leaves transcript on clipboard without exclusion markers). If `paste_tx` fails to publish, `Stealth` falls back to `paste_direct` (typing) rather than a plain clipboard write that would leak into history. `paste_tx/windows.rs` `OpenClipboard` now retries 10×20ms on snapshot/publish/restore. **Handy pasteboard** (`pasteboard.rs`) now calls `clipboard::paste` just like dictation (`actions.rs`), so one UI setting governs both outputs; direct typing is no longer hardcoded in the picker. `PasteMethod` UI fallback default = `stealth` (non-Linux), `change_paste_method_setting` accepts `stealth`, `bindings.ts` union updated, `pasteMethod.options.stealth` added to all locales (English fallback outside en/zh/zh-TW). | `src-tauri/src/{settings.rs,clipboard.rs,pasteboard.rs}`, `src-tauri/src/paste_tx/{mod.rs,windows.rs}`, `src-tauri/src/shortcut/mod.rs`, `src/components/settings/PasteMethod.tsx`, `src/pasteboard/Pasteboard.tsx`, `src/bindings.ts`, `src/i18n/locales/*/translation.json`, `design.md`, `FORK_MAINTENANCE.md` |
| `2778abfc` | `feat(settings): align fork defaults (Shift+V pasteboard, DebugMinimal overlay, never unload)` | Default shortcut for `pasteboard` is `shift+v` on all platforms (was `ctrl+shift+f9` on Windows); `get_settings` now also refreshes stored `default_binding` metadata from factory defaults (leaving user `current_binding` untouched) so Reset uses the new default. `default_overlay_style()` returns `OverlayStyle::DebugMinimal` on all platforms (was `Live` / `None` on Linux). `ModelUnloadTimeout` `#[default]` changed `Min5` -> `Never`. `clipboard_handling` default stays `DontModify` (never writes system clipboard). Fixed settings dropdown value mismatches: `ShowOverlay.tsx` `debug_minimal` -> `debugminimal` (Rust serde `lowercase` value is `debugminimal`, mismatch made dropdown render blank placeholder despite store holding `debugminimal`), `ModelUnloadTimeout.tsx` option values `min2`/`min5`/... -> `min_2`/`min_5`/... (Rust `snake_case`; mismatch caused `set_model_unload_timeout` serde rejection). `change_overlay_style_setting` accepts both `debugminimal` and `debug_minimal`. Unit test `fork_defaults_align_overlay_clipboard_pasteboard_and_unload` locks these defaults and parses `shift+v`. | `src-tauri/src/{settings.rs,shortcut/mod.rs}`, `src/components/settings/{ShowOverlay.tsx,ModelUnloadTimeout.tsx}`, `FORK_MAINTENANCE.md` |
| `ab1449ad` | `feat(live): soft-cap live chunks on long-form models and default to 1 s pause` | Cuts at natural pauses instead of chopping phrases at the live max for native long-form models (Cohere, Whisper): `ChunkProfile` gains `soft_max` + `hard_max_chunk` + `hard_ceiling()` + `with_soft_max(secs)`. `AppSettings::live_chunk_profile_for_model(long_form)` enables `soft_max` for `supports_long_form` models with `LIVE_LONG_FORM_HARD_CAP_SECS = 40.0` (never below `max_chunk`); non-long-form models keep a hard `max_chunk`. In `push_eager`, once `pending >= max_chunk` on a soft profile, cut at the latest pause midpoint within `[max(max_chunk - lookback, min_chunk), hard_ceiling]` whose VAD gap >= 0.4 s (`SOFT_CAP_PAUSE_SAMPLES`); only at `hard_ceiling` fall back to `hard_cut_point` (passes absolute `start + hard_ceiling`, plus a `cut <= self.start` non-advancing guard). Default `live_chunk_pause_secs` (and `EAGER_PAUSE_SAMPLES`) lowered 1.5 -> 1.0 s (user store set to 1.0 at install); min stays 2.5 s, max 25 s. Engine-native chunkers/limits (e.g. Cohere 30 s single-pass / 35 s energy-chunk cap) still apply inside each decoded chunk. Wired into `LiveSession::begin` and `DebugReporter` thresholds; `en`/`zh` `chunkTiming.max.description` updated; `ChunkTiming.tsx` fallback 1.0. 24 chunking tests pass (4 new soft-cap tests); `live_chunk_profile_clamps_and_orders_settings` updated. | `src-tauri/src/audio_toolkit/chunking.rs`, `src-tauri/src/settings.rs`, `src-tauri/src/managers/transcription/{live.rs,debug.rs}`, `src/components/settings/ChunkTiming.tsx`, `src/i18n/locales/{en,zh}/translation.json`, `FORK_MAINTENANCE.md` |
| `171df091` | `feat(pasteboard): frameless caret-anchored picker that hides on focus loss` | Positions the Windows pasteboard picker like Win+V on every open, before showing it (native `SetWindowPos` with `SWP_NOACTIVATE \| SWP_NOZORDER`, physical pixels): anchor from `GetGUIThreadInfo` `rcCaret` converted via `ClientToScreen` (filtered to plausible caret sizes inside the foreground window), falling back to the mouse cursor when inside the foreground window, else the foreground window rect. Prefers below the caret, flips above near the bottom/taskbar, and clamps final outer bounds into the monitor `rcWork` (`MonitorFromRect` / `GetMonitorInfoW`) so edge carets never push the popup off-screen. Pure `picker_position` has unit tests for right/bottom/left/top edges, negative-coordinate secondary monitors and oversized popups (which also caught and fixed an unclamped `above_y` overflow). Like Win+V, clicking outside the picker dismisses it: a Windows `WindowEvent::Focused(false)` handler defers to the next main-loop turn and hides the picker only if `GetForegroundWindow()` is no longer its HWND (so focus moving to its own WebView2 child on click does not close it, and outside clicks are not overridden by `previous_foreground::restore()`). Drops the OS title bar: frameless window (`decorations(false).transparent(true).shadow(false)`), rounded 12px themed card (`border-radius`, `var(--color-background)`, `var(--color-line)` border, CSS drop shadow) inside a 10px transparent gutter (`pb-frame`), custom drag header (`data-tauri-drag-region` on header and title spans, `core:window:allow-start-dragging` added to `default.json`) with pink accent dot, single-line title (`pasteboard.title`) and a `lucide-react` `X` close button (`commands.pasteboardHide()`, localized via `common.close`). Removed the explanatory `pasteboard.subtitle` header line (key deleted from all 29 locales, `.pb-subtitle`/`.pb-title-block` CSS removed); its explanation stays in `pasteboard.rs` module docs and as Counter example 1 in root `design.md` (prose that explains behavior contracts belongs in comments/design notes, not compact chrome). Default outer size 440x500 so visible card stays ~420x480. | `src-tauri/src/pasteboard.rs`, `src/pasteboard/{Pasteboard.tsx,Pasteboard.css}`, `src-tauri/capabilities/default.json`, `src/i18n/locales/*/translation.json`, `design.md`, `FORK_MAINTENANCE.md` |
| `a00f1b06`  | `fix(live): tune live chunking on real recordings (25 s max, pause-snapped hard cuts)` | Defaults now `target=12`, `max=25`, `min=2.5`, `pause=1.5` s (was 6/10/2.5/1.5). On 92 saved recordings (1350 s, earshot VAD), confirmed VAD pauses max out at 0.788 s so a 1.5 s pause threshold never fires and the old default made 100% of non-final cuts blind 10 s hard cuts (WER 2.67% vs whole-clip decode, 2 trailing "Thank you." hallucinations). Eager hard cuts now snap back up to 3 s (`hard_cut_lookback` / `hard_cut_point`) to the latest pause midpoint with gap ≥120 ms (or quietest 3-frame peak window, ties nearest max), and `finish()` keeps a tail after a cut only with ≥250 ms (`MIN_SPEECH_SAMPLES`) speech overlap (`has_speech_after`) instead of `segment.end > start` (tripped by 30 ms speech pad). `--chunk-secs` accepts optional 5th `LOOKBACK`; `--bench-live` JSON `profile` adds `pause_secs` and `hard_cut_lookback_secs`. Result: WER 0.39% vs whole-clip (macro 0.10%, 0 files >10% WER, 0 "Thank you."), 113 chunks avg 11.95 s, release mean 0.661 s / p95 1.327 s / max 1.568 s (vs 1.841 s), backlog max 0.00 s. | `src-tauri/src/{settings.rs,cli.rs,audio_toolkit/chunking.rs,managers/transcription/bench.rs}`, `src/components/settings/ChunkTiming.tsx`, `src/i18n/locales/{en,zh}/translation.json`, `FORK_MAINTENANCE.md` |
| `1b792408`  | `feat(live): make chunk timing settings configurable (default 1.5 s pause)`            | Live chunk timing is now four persisted `AppSettings` fields — `live_chunk_pause_secs` (1.5 s), `live_chunk_target_secs` (6 s), `live_chunk_max_secs` (10 s), `live_chunk_min_secs` (2.5 s) — clamped/ordered by `AppSettings::live_chunk_profile()` and read on every recording, so changing them needs no rebuild or restart. Added sliders in Settings → Advanced → Transcription (`ChunkTiming.tsx`) with four `change_live_chunk_*_setting` commands, `--chunk-secs TARGET,MAX,MIN[,PAUSE]` for the benchmark, and a `pause_secs` field on the debug event/overlay thresholds. Also finishes the 1.5 s pause rule: a pause cut now requires the profile's pause threshold (no `pending >= target` shortcut), so a 1 s pause never cuts a live chunk.                                                                                              | `src-tauri/src/{settings.rs,shortcut/mod.rs,lib.rs,cli.rs,audio_toolkit/chunking.rs,managers/transcription/{live,debug,bench}.rs,managers/transcription.rs}`, `src/components/settings/{ChunkTiming.tsx,advanced/AdvancedSettings.tsx}`, `src/stores/settingsStore.ts`, `src/overlay/DebugOverlay.tsx`, `src/bindings.ts`, `src/i18n/locales/*/translation.json`, `FORK_MAINTENANCE.md` |
| `6d7f9eee`  | `fix(live): relax pause chunking and drop trailing silence chunks`                     | Live `LIVE` profile relaxed from 4/7/1.5 s to 6/10/2.5 s (target/max/min) and the early-pause threshold from 300 ms to 1 s, so brief thinking pauses no longer split chunks and chunks are longer. In eager `finish()`, a tail after a cut with no confirmed speech segment (the rest of the pause that cut the previous chunk, or pre-close silence) is dropped instead of decoded as its own chunk: Cohere Nano transcribed those 0.2–0.3 s silence-only tails as "Thank you." (and occasionally "Okay."), and dropping them removes the hallucination at the source. Dropped samples remain counted in `samples()`.                                                                                                                                                                                                                                 | `src-tauri/src/audio_toolkit/chunking.rs`, `managers/transcription/policy.rs`, `cli.rs`, `FORK_MAINTENANCE.md`                                                                                                                                                                                                                                                                          |
| `f2a69143`  | `feat(pasteboard): add session-only Handy pasteboard with shortcut picker`             | Adds Handy's own pasteboard: an in-memory list of recent dictation texts (no audio, never written to disk, gone when Handy quits), separate from the system clipboard and from History. Every finished dictation with non-empty final text is recorded (deduped against the newest entry, capped at 50). A new `pasteboard` shortcut binding (default `ctrl+shift+f9` on Windows, `option+shift+f9` on macOS, `ctrl+alt+shift+f9` on Linux) opens/toggles a small always-on-top picker window (`pasteboard`); choosing an entry (click, ↑/↓ + Enter) hides the picker, hands focus back to the previously focused window, and types the transcript with the direct-typing path (`clipboard::type_text_direct`), so the system clipboard is never touched. Esc or the shortcut again closes the picker. The shortcut is editable in Settings → General. | `src-tauri/src/pasteboard.rs` (new), `src-tauri/src/actions.rs`, `src-tauri/src/clipboard.rs`, `src-tauri/src/settings.rs`, `src-tauri/src/lib.rs`, `src-tauri/capabilities/default.json`, `src/pasteboard/*` (new), `vite.config.ts`, `src/components/settings/general/GeneralSettings.tsx`, `src/bindings.ts`, `src/i18n/locales/*/translation.json`, `FORK_MAINTENANCE.md`           |
| `b3582446`  | `fix(debug): keep top timeline and VAD state live while a chunk decodes`               | `AudioClock` now keeps every scored frame of the recording (peaks + probs; the 12 s raw window is the tail of those vectors). The gated top timeline, playhead, waveform, VAD now/speech/silence/pause fields and the growing pending tail are computed from the clock's own VAD on both `audio_tick` (audio delivery thread) and worker snapshots, so the debug overlay stays live while the decode worker is busy and the chunker is behind its queue; only chunk cuts/chunk entries still wait for the chunker. Falls back to the chunker's frames if the clock VAD was never attached.                                                                                                                                                                                                                                                             | `src-tauri/src/managers/transcription/debug.rs`, `FORK_MAINTENANCE.md`                                                                                                                                                                                                                                                                                                                  |
| `54d4922e`  | `fix(live): use aggressive pause chunking for long-form models too`                    | Removes `LIVE_LONG`/`live_for`; native long-form models (Cohere, Whisper) now use the same aggressive `LIVE` profile as every other non-streaming model (`4/7/1.5`, eager): cut at the first confirmed pause after 1.5 s, any pause after 4 s, 7 s hard cap. `10/15/10` was rejected because a short sentence followed by a long pause was not processed until 10 s accumulated (bad release-to-text feel). `policy.rs` still routes all non-streaming models to live chunking when `long_form_chunking` is ON.                                                                                                                                                                                                                                                                                                                                        | `src-tauri/src/audio_toolkit/chunking.rs`, `managers/transcription/{policy,live,bench,debug}.rs`, `lib.rs`, `cli.rs`                                                                                                                                                                                                                                                                    |
| `83ad49b8`  | `feat(live): decode native long-form models live with longer chunks`                   | First cut of the long-form live idea: policy change so long-form models decode live, with `ChunkProfile::LIVE_LONG` (10/15/10 s, eager). Profile layout superseded by `54d4922e`; the policy change remains.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | `audio_toolkit/chunking.rs`, `managers/transcription/{policy,live,debug,bench}.rs`, `lib.rs`, `cli.rs`                                                                                                                                                                                                                                                                                  |
| `9feec631`  | `fix(debug): keep live timelines up across model load and batch-only models`           | Cherry-pick of `61c3282f`: pre-load `waiting` debug reporter + raw-window VAD so the overlay stays alive while the model loads; batch-only monitor session (VAD-only chunker, `planned` chunks, `Ok(None)` → batch on release); fixed silence/blip pause cuts in the eager chunker; waveform bucketing fixes.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | `actions.rs`, `audio_toolkit/chunking.rs`, `managers/transcription.rs`, `managers/transcription/debug.rs`, `DebugOverlay.tsx`, `RecordingOverlay.css`, `bindings.ts`                                                                                                                                                                                                                    |
| `241c812f`  | `docs: add FORK_MAINTENANCE.md ledger for fork changes`                                | Introduced this file.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | `FORK_MAINTENANCE.md`                                                                                                                                                                                                                                                                                                                                                                   |
| `615abafb`  | `ci: checkout manually so the reserved COM2 sponsor image stays out of the worktree`   | Replaces `actions/checkout` in the fork CI with a manual `git init` + sparse checkout (`/*`, `!/sponsor-images/`) + `core.protectNTFS=false`. Upstream added `sponsor-images/com2.png` (`1726a6d5`); `COM2` is a reserved DOS device name, so checkout on Windows fails with `invalid path 'sponsor-images/com2.png'`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | `.github/workflows/commit-build.yml`                                                                                                                                                                                                                                                                                                                                                    |
| `c40e33d6`  | `ci: skip sponsor-images on Windows checkout; com2.png is a reserved device name`      | First sparse-checkout attempt using the checkout action's `sparse-checkout` input (kept for history; superseded by `615abafb`).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | `.github/workflows/commit-build.yml`                                                                                                                                                                                                                                                                                                                                                    |
| `4fe3277d`  | `ci: build Windows handy.exe per commit with downloadable artifacts`                   | Adds the per-commit Windows build workflow (artifact `handy-win64-<sha7>`) and `scripts/handy-gh-build.ps1`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | `.github/workflows/commit-build.yml`, `scripts/handy-gh-build.ps1`                                                                                                                                                                                                                                                                                                                      |
| `edd61dd9`  | `feat(overlay): add debug_minimal overlay style`                                       | Adds `overlay_style = debug_minimal` ("Debug · Minimal"): only the speech-gated timeline + raw sliding window + per-chunk decode-time bars; drops thresholds/VAD rows, notes, chunk list; overlay height 300 instead of 460.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | `src-tauri/src/overlay.rs`, `settings.rs`, `shortcut/mod.rs`, `actions.rs`, `transcription.rs`, `transcription/debug.rs`, `src/overlay/DebugOverlay.tsx`, `RecordingOverlay.tsx`, `RecordingOverlay.css`, `ShowOverlay.tsx`, `bindings.ts`, en/zh translations                                                                                                                          |
| `f58ba2ba`  | `fix(debug): align waveform buckets to exact speech-sample positions`                  | Debug waveform buckets line up with speech-gated samples.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | `src-tauri/src/managers/transcription/debug.rs`                                                                                                                                                                                                                                                                                                                                         |
| `14086c68`  | `fix(debug): stop worker ticks being starved by audio-tick and chunk-event throttling` | Debug tick emission no longer starved by audio ticks / chunk events.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | `transcription/chunked.rs`, `transcription/debug.rs`                                                                                                                                                                                                                                                                                                                                    |
| `0ef89194`  | `fix(live): hand router to a new session when a previous worker is still active`       | Stream router rebinding fix across sessions.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | `transcription.rs`, `debug.rs`, `RecordingOverlay.tsx`                                                                                                                                                                                                                                                                                                                                  |
| `102936d2`  | `local: debug overlay, eager live chunking, live-chunk benchmark`                      | Base feature commit: debug overlay + `DecodeDebugEvent`/`DebugReporter`/`AudioClock`, eager live chunk profile (`ChunkProfile::LIVE`), headless benchmark CLI (`--bench-live`, `--chunk-secs`, `bench.rs`, `-f` etc.), `.cargo/config.toml` `/utf-8` flag for MSVC on ANSI codepages.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | 23 files across `src-tauri/src/` and `src/overlay/`, `.cargo/config.toml`                                                                                                                                                                                                                                                                                                               |

## Feature areas — where to look

### Modifier-only hotkey release and output gate

- `src-tauri/vendor/handy-keys` is a copy of `handy-keys 0.3.5` (pinned via
  `[patch.crates-io]` in `src-tauri/Cargo.toml`) carrying fork fixes in
  `src/manager.rs` (`ManagerState::process_event`): a modifier-only hotkey
  (e.g. `ctrl_left+alt_left`) releases only when **none** of its modifiers are
  still held, instead of on the first partial release, and the first partial
  release instant is reported on the final `HotkeyEvent.first_released_at`
  (`types/hotkey.rs`). Keyed hotkeys keep the upstream semantics (release on
  their key-up / modifier mismatch). Hold-vs-tap (`finish_hold`) is measured to
  `first_released_at` (when the user started letting go), not to the last
  key-up, so a staggered Ctrl/Alt release does not turn a tap into a hold.
  In `src/platform/windows/listener.rs` the inert mask (`MENU_MODIFIERS` /
  `needs_menu_mask` / `send_menu_mask`) also covers `SHIFT`/`CTRL`: swallowing
  the key of a Shift/Ctrl hotkey (e.g. `shift+v`) with no substitute key made
  Microsoft Pinyin read a lone Shift tap and toggle Chinese/English. Re-apply
  both diffs when upstream bumps `handy-keys` (the `ManagerState` and
  `menu_mask_*` tests in that file pin the behavior).
- `src-tauri/src/transcription_coordinator.rs`: `KeyReleaseGate` (held/open,
  `Condvar`) gates the paste. A press-triggered stop (toggle, or a locked
  hold-or-toggle session) emits `Effect::Stop { hold_output: true }` and holds
  the gate before the pipeline starts; the release of that binding emits
  `Effect::ReleaseOutput` and opens it (also handled after the pipeline
  drained). External triggers (`send_external_input`, CLI/signal) never hold;
  cancel and a new start open the gate. `TranscriptionCoordinator::wait_for_key_release(timeout)`
  is the waiter API.
- `src-tauri/src/actions.rs`: the dictation paste thread calls
  `wait_for_key_release(KEY_RELEASE_WAIT_TIMEOUT = 30 s)` before `utils::paste`
  and re-checks cancellation, so the paste chord (Ctrl+V) is never injected
  while the hotkey modifiers are still down (which made Ctrl+Alt+V read as
  Alt+V in IDEs and re-armed the modifier-only hotkey through the injected
  Ctrl). 30 s is only a lost-key-up safety net; the gate opens on the real
  full release (a 2 s fallback made the text appear while a key was still
  held).

### Handy pasteboard (session-only recall picker)

- `src-tauri/src/pasteboard.rs`: `Pasteboard` (`Mutex<VecDeque<PasteboardEntry>>`, max 50,
  newest first, empty text ignored, consecutive repeats update timestamp), managed in
  `initialize_core_logic`; `record()` is called from `actions.rs` with the dictation's
  `final_text` (post-processed/hooked text, before paste) so an entry exists even when
  pasting fails or `PasteMethod::None` is set. Nothing is persisted and no audio is kept.
- Shortcut binding `pasteboard` (`settings.rs` default, `ACTIONS_MAP` → `PasteboardAction`
  → `pasteboard::show_pasteboard`), editable via `ShortcutInput shortcutId="pasteboard"`
  in `GeneralSettings.tsx`; i18n under `settings.general.shortcut.bindings.pasteboard`.
- Window label `pasteboard` (Tauri capability `default.json` lists it), URL
  `src/pasteboard/index.html`, created lazily, toggled by the shortcut, hidden on close
  (the app-wide `CloseRequested` handler in `lib.rs` hides windows). Frameless and transparent on all platforms
  (`decorations(false).transparent(true).shadow(false)`); the app-draws-own-chrome card lives in `Pasteboard.tsx`/
  `Pasteboard.css` (`.pb-frame` 10px transparent margin, `.pb-root` rounded card, custom `.pb-header` drag region
  with close button, `data-tauri-drag-region` backed by `core:window:allow-start-dragging`). No subtitle sentence in the header: behavior contracts live in comments and `design.md` (Counter example 1), not UI chrome.
- Non-activating Windows picker (`src-tauri/src/pasteboard.rs` `picker_capture`): the
  builder uses `focusable(false)` → `WS_EX_NOACTIVATE`, and revealing never calls
  `set_focus` (that made tao inject an Alt tap while Shift was held → Alt+Shift input
  language switch, and a focused picker reset the previous app's Microsoft Pinyin mode
  between 中/英). The user's app keeps foreground focus, IME mode and input. While
  visible, a helper thread registers only ↑/↓/Enter/Esc through `RegisterHotKey`
  (no low-level input routing) and forwards `pasteboard-key` events to the picker; it
  also hides on outside left clicks (`GetAsyncKeyState(VK_LBUTTON)` + `GetCursorPos`
  vs picker rect) and when `GetForegroundWindow` changes away from the owner app.
  `hide_pasteboard_on_main` stops the helper. Non-Windows keeps normal focus + React
  window `keydown`.
- Placement (`position_before_show` → `position_pasteboard_on_windows` on Windows):
  computed while the target app is still foreground and applied via native
  `SetWindowPos` before `window.show()` (builder uses `visible(false)` so there is
  no jump from center). Anchor priority: `GetGUIThreadInfo` caret (`rcCaret` +
  `ClientToScreen`, size and foreground-bounds sanity checks) → cursor if inside
  foreground window → foreground window rect (centers picker over it). Pure
  `picker_position` prefers below, flips above, and clamps outer bounds to the
  monitor `rcWork` (taskbar-safe); unit tests cover all screen edges and negative
  secondary-monitor coordinates. Non-Windows keeps `window.center()`.
- Picker (`src/pasteboard/Pasteboard.tsx`): loads `pasteboard_list`, refreshes on window
  `focus` and the `pasteboard-refresh` event, ↑/↓ moves selection, Enter/click calls
  `pasteboard_paste(id)`, Esc calls `pasteboard_hide()`. On Windows ↑/↓/Enter/Esc arrive
  via the `pasteboard-key` event from the Rust capture helper. Text is shown newest first with
  a time label; blank state explains entries last for this session.
- `pasteboard_paste` hides the picker, spawns a thread that waits for focus to return
  (Windows: `previous_foreground` captures/restores the foreground `HWND` around show/hide),
  then calls the **same `clipboard::paste` entry point as normal dictation** so the picker
  follows `settings.paste_method` (Stealth by default — not hardcoded direct typing).
  `PasteOutcome::Blocked` raises `PasteBlockedElevated` and errors raise `PasteFailed`.
  The old hardcoded `clipboard::type_text_direct` helper was removed as unused.
- `src/bindings.ts` was updated by hand for the three commands + `PasteboardEntry`; a
  debug-dev run of the app regenerates it via specta.

### Debug overlay

- Styles: `OverlayStyle::{None, Minimal, Live, Debug, DebugMinimal}` in
  `src-tauri/src/settings.rs`; serialized values `debug` / `debug_minimal` parsed in
  `src-tauri/src/shortcut/mod.rs`; UI options in
  `src/components/settings/ShowOverlay.tsx`; i18n key
  `settings.advanced.overlay.style.options.debug_minimal` (en + zh).
- Window/state in `src-tauri/src/overlay.rs`: `OVERLAY_DEBUG_WIDTH = 620`,
  `OVERLAY_DEBUG_HEIGHT = 460`, `OVERLAY_DEBUG_MIN_HEIGHT = 300`,
  `DEBUG_STATE = "debug"`, `DEBUG_MIN_STATE = "debug_minimal"`,
  `show_debug_panel(app, minimal)`.
- Events: `DecodeDebugEvent` + `DebugReporter` + `AudioClock` in
  `src-tauri/src/managers/transcription/debug.rs`. `ChunkDebugInfo.state` is one of
  `decoding | done | failed | planned` (`planned` = VAD-only monitor preview, no
  decode). Threshold fields in the event are refreshed from `chunker.profile()`.
- Contract: top track = speech-gated timeline (`recorded_secs`, `waveform`, chunks'
  `gated_start_secs`/`gated_end_secs`, `cut_secs`); bottom = raw sliding window
  (`raw_recorded_secs`, `window_waveform`, `window_vad`, `window_bucket_secs`,
  `window_secs`) from `AudioClock`'s own real-time VAD. Chunker exposes `probs()` and
  `frame_peaks()`. `AudioClock` keeps the whole recording's frames so `audio_tick`
  refreshes the top timeline, VAD state and pending tail from the clock's VAD while
  the worker decodes a chunk; chunk cuts/entries still arrive from the chunker when
  it drains its queue. The 12 s raw window is the tail of the clock's frame vectors.
- Minimal variant (`DebugOverlay.tsx` prop `variant: "detailed" | "minimal"`): two
  timelines only, plus the `.dbg-decode` row of per-chunk decode-time bars. The bar
  row filters out `state === "planned"` chunks.
- Text preview (`PreviewTextBox` in `DebugOverlay.tsx`): `chunked` mode renders
  `DecodeDebugEvent.preview_text` (joined `done` chunk `text`s, each run through
  `PreviewScript` in `chunked.rs`); `stream` mode renders `streamText` passed down
  from `RecordingOverlay.tsx` (`committed` + `tentative`). Hovering a chunk row in
  detailed mode shows that chunk's decoded text tooltip.
- Routing policy in `src-tauri/src/managers/transcription/policy.rs` (upstream file,
  modified by the fork): `live_decode` → `Stream` if streaming; `Chunked` if
  `long_form_chunking` ON for **any** non-streaming model, including native long-form
  ones; otherwise `None` (nothing until release, then batch). The live decode always
  uses `AppSettings::live_chunk_profile_for_model(info.supports_long_form)` (timings default 12/25/2.5 s with a 1.0 s pause, eager; `soft_max` on for long-form models with a 40 s hard ceiling, off for others). `batch_decode` is
  unchanged: long-form
  and streaming models decode a clip in one run (`Whole`), only non-long-form
  non-streaming models get batch `Chunked` (30/40/5). Upstream's original rule skipped
  live chunking for `long_form` models (`long_form_chunking && !model.long_form`);
  the fork deliberately removes that guard. In vendored `transcribe-cpp 0.6.0`,
  Cohere (`cohere`, `cohere_v2`), Whisper and `gigaam` advertise `LONG_FORM = true`;
  `qwen3_asr`, `parakeet`, etc. do not.

### Eager live chunking

- `src-tauri/src/audio_toolkit/chunking.rs`: `ChunkProfile::BATCH` = 30/40/5 s
  (`eager: false`); `LIVE` = 12/25/2.5 s (target/max/min) with a 1.0 s pause and
  3 s hard-cut lookback (`eager: true`, `soft_max: false`); `from_secs(target,
  max, min)` is eager with the default 1.0 s pause and 3 s lookback;
  `with_pause(secs)`, `with_soft_max(hard_secs)` and `with_hard_cut_lookback(secs)`
  (`0` = exact hard cut) override them. `hard_ceiling()` is `hard_max_chunk.max(max_chunk)`
  when `soft_max`, else `max_chunk`. Live decoding uses
  `AppSettings::live_chunk_profile_for_model(info.supports_long_form)`: long-form
  models get `soft_max` with a 40 s hard ceiling (`LIVE_LONG_FORM_HARD_CAP_SECS`),
  others keep a hard `max_chunk`. Lookback is the 3 s `EAGER_HARD_CUT_LOOKBACK_SAMPLES`.
- Eager cut rules (`Chunker::push_eager`): score per frame; cut at the trailing
  confirmed pause (midpoint of the pause after the current chunk's last speech
  segment) once `pending >= min` and the gap is `>= profile.pause`. Past `max` on a
  `soft_max` profile, cut at the latest pause midpoint with gap >= 0.4 s
  (`SOFT_CAP_PAUSE_SAMPLES`) in the `[max - lookback, ceiling]` window and keep
  waiting for a natural pause instead of hard-cutting at `max`; only at
  `hard_ceiling()` fall back to `hard_cut_point` (`start + hard_ceiling()`). Non-soft
  profiles call `hard_cut_point` at `max` as before: within `[max - hard_cut_lookback, max]`
  cut at the latest pause midpoint whose gap is ≥120 ms (`HARD_CUT_MIN_GAP_SAMPLES`);
  if no such pause exists, cut at the quietest VAD frame by 3-frame mean peak
  (ties go to the point nearest `max`); with lookback 0, cut at exact `start + max`.
  A `cut <= self.start` guard prevents any non-advancing loop. `finish()` emits the
  remaining tail as the last chunk unless it is speechless/sliver-only after a cut.
  With default settings on a long-form model: a 1.0 s confirmed pause after ≥2.5 s
  cuts at the pause midpoint; after 25 s the next >=0.4 s pause cuts; only continuous
  speech without even a 0.4 s pause up to 40 s triggers a hard cut. `target` (12 s)
  is only used by batch `plan_cuts` and shown in thresholds.
- Live chunk timing settings (no rebuild needed): `live_chunk_pause_secs`
  (`0.3..=3.0`, default 1.0), `live_chunk_min_secs` (`1..=5`, 2.5),
  `live_chunk_target_secs` (`2..=15`, 12), `live_chunk_max_secs` (`4..=25`, 25) in
  `settings.rs`; `AppSettings::live_chunk_profile()` clamps each and orders
  `min <= target <= max` for hand-edited stores. Sliders in Settings → Advanced →
  Transcription (`ChunkTiming.tsx`, i18n `settings.advanced.chunkTiming.*`),
  commands `change_live_chunk_{pause,target,max,min}_setting`, persisted in
  `settings_store.json`; `LiveSession::begin` and the debug overlay thresholds
  read `live_chunk_profile_for_model(info.supports_long_form)` on the next
  recording; the monitor session and `--bench-live` (when `--chunk-secs` is
  omitted) use the base `live_chunk_profile()`. `max.description` in `en`/`zh`
  documents the long-form soft cap vs hard cap.
- Trailing-silence drop: in eager `finish()`, when `start > 0` (a chunk was already
  cut) and `has_speech_after` finds less than `MIN_SPEECH_SAMPLES` (250 ms) of
  overlap with speech segments after `start`, the tail is not emitted as a chunk.
  Earlier it only checked `segment.end > start`, which the 30 ms `SPEECH_PAD` on
  segment ends tripped on 0.11–0.6 s silence tails after a hard cut: Cohere Nano
  decoded those tails as "Thank you.". Skipping them (and avoiding sliver tails
  via hard-cut lookback) removes the hallucination. `samples()` still counts the
  dropped audio so the whole-recording check in `live.rs` passes; a clip with no
  cuts at all (`start == 0`) is never dropped.
- `thresholds(profile)` feeds the overlay and benchmark; `bench_live_chunked` uses the
  same chunker.

### Headless CLI and benchmark

- `src-tauri/src/cli.rs`, `src-tauri/src/lib.rs` (`run_headless_transcription`),
  `src-tauri/src/managers/transcription/bench.rs`.
- Headless flags run as their own instance (single-instance forwarding is skipped):
  `-f/--transcribe-file WAV`, `--model ID`, `--device-index N`, `--list-devices`,
  `--list-models`, `--repeat N`, `--bench-live`, `--chunk-secs TARGET,MAX,MIN[,PAUSE[,LOOKBACK]]`,
  `--json`. Stdout is clean; logs go to stderr.
- `-f` without `--bench-live` runs the batch path (`batch_decode` → `Whole` for
  long-form models, `Chunked` otherwise). `--bench-live` simulates the live eager
  chunked path with a simulated clock; default profile is the current chunk timing
  settings (defaults 12/25/2.5/1.5), overridable with `--chunk-secs TARGET,MAX,MIN[,PAUSE[,LOOKBACK]]`
  for experiments (`LOOKBACK` defaults to 3 s, `0` forces exact-max hard cuts).
  JSON `profile` includes `pause_secs` and `hard_cut_lookback_secs`.
- On Windows the release exe is a GUI-subsystem binary: capture output with
  `Start-Process -Wait -RedirectStandardOutput/...`, not a bare `&` pipeline.
- Dev data dir: `APPDATA=D:\IDE\UserData\AppData\Roaming` (settings, history,
  recordings); benchmark clip is
  `D:\IDE\UserData\AppData\Roaming\com.pais.handy\handy-1798172444.wav` (152.83 s).

### Per-commit CI builds

- `.github/workflows/commit-build.yml`: Windows x64 only; triggers `push` to
  `debug-overlay` and `workflow_dispatch` with `inputs.ref` (commit SHA, branch or
  tag). `run-name: "Build <ref|sha>"`; concurrency group per ref.
- Artifact `handy-win64-<sha7>` = `handy.exe` + `build-info.txt` (commit, subject,
  version, `exe_sha256`, `built_at`, run URL), retention 90 days (repo setting is 90).
  Build is `bun run tauri build --no-bundle`; Rust cache key
  `commit-build-windows-x64` (`cache-bin: false`); Vulkan SDK 1.4.309.0 via
  `humbletim/install-vulkan-sdk@v1.2` plus `vcpkg install spirv-headers:x64-windows`
  on `CMAKE_PREFIX_PATH` (same recipe as upstream `build.yml` Windows x64).
- Checkout is manual (`git init` / sparse-checkout / `core.protectNTFS=false`) to
  keep `sponsor-images/com2.png` out of the worktree; see `615abafb` above.
- `workflow_dispatch` works even though `commit-build.yml` is not on `main`
  (dispatch tested with `gh workflow run commit-build.yml --ref debug-overlay -f
ref=<sha>`); the default branch stays untouched.
- `scripts/handy-gh-build.ps1` (Windows): `list` (default), `status`, `build <ref>`,
  `use <ref>` (`-NoBuild`, `-NoWait`). `use` resolves the ref via GitHub API, finds
  artifact `handy-win64-<sha7>` by name, dispatches + waits if missing, downloads to
  `D:\BuildTools\Cache\handy-gh-builds\<full sha>\`, verifies `exe_sha256`, stops
  running Handy, backs up the installed exe to `installed-backups\`, copies the new
  `handy.exe` and writes `D:\Program Files\Handy\handy.exe.build-info.txt`.
- `gh`/`git` need the local proxy. On 2026-12-25 the env pointed at `127.0.0.1:2080`
  while the live listener was `127.0.0.1:7890`; set `HTTPS_PROXY`/`HTTP_PROXY`
  explicitly if calls fail with `proxyconnect`.

## Local build and daily use (this Windows machine)

- Toolchain: Rust (`D:\BuildTools\Rust`), Bun (`D:\BuildTools\Bun\bin\bun.exe`),
  MSVC Build Tools, CMake (`D:\BuildTools\CMake\bin`), Vulkan SDK
  (`D:\BuildTools\Vulkan`), `CARGO_TARGET_DIR=D:\BuildTools\Cache\cargo-target`,
  rust-lld linker. Repo `.cargo/config.toml` carries the `/utf-8` MSVC flag.
- Daily-use binary: build with `bun run tauri build --no-bundle` (release exe at
  `D:\BuildTools\Cache\cargo-target\release\handy.exe`, embedded `dist/` UI).
  **Never** use raw `cargo build --release` for the installed exe: it leaves
  `devUrl=http://localhost:1420` and shows "localhost refused to connect".
- Swapping: stop Handy first (single instance + file lock), back up the existing
  `D:\Program Files\Handy\handy.exe` (keep `handy.exe.bak` untouched; `scripts/
handy-gh-build.ps1` saves timestamped backups under `installed-backups\`), copy the
  new exe, update `handy.exe.build-info.txt`. Launch detached with
  `Invoke-CimMethod -ClassName Win32_Process -MethodName Create` — `Start-Process`
  from an agent shell dies when the shell exits.
- Installed exe on 2026-12-25 (late evening): local release build of commit `54d4922e`
  (sha256 `421f4169095a0786…`), marker in `handy.exe.build-info.txt`; previous
  binaries are in `installed-backups\`. Always check `scripts\hady-gh-build.ps1
status` rather than trusting this line.
- Dev data dir uses `APPDATA=D:\IDE\UserData\AppData\Roaming`; normal profile is
  `C:\Users\fatty\AppData\Roaming\com.pais.handy`.
- Windows sparse-checkout gotcha: the local repo excludes `sponsor-images/` (via
  `.git/info/sparse-checkout`: `/*` and `!/sponsor-images/`). `sponsor-images/com2.png`
  is a reserved DOS device name and cannot exist on NTFS; keep all five
  `sponsor-images/*` entries in the index as skip-worktree entries, e.g.:

  ```powershell
  git -c core.protectNTFS=false update-index --skip-worktree -- `
    sponsor-images/boltai.jpg sponsor-images/cantydigital.png `
    sponsor-images/com2.png sponsor-images/epicenter.png sponsor-images/wordcab.png
  ```

  Never run plain `git reset` / `git read-tree` with `core.protectNTFS` on: it fails
  with `invalid path 'sponsor-images/com2.png'` and can leave the index empty.
  Known index/cache-tree bug on this repo: `git status` or a commit/cherry-pick can
  silently show a wrong deletion (e.g. a bogus staged deletion, or a commit dropping
  `src-tauri/.gitignore`) even though the tree is fine. Whenever a commit or
  cherry-pick looks off, check `git show --stat HEAD`; recover by backing up
  `.git/index`, running `git -c core.protectNTFS=false read-tree <commit>` (to rebuild
  the index from a tree), re-adding the intended files, marking the five
  `sponsor-images/*` entries skip-worktree as above, and confirming `git status` is
  clean (`working tree clean`, `99% of tracked files present`). Local config also has
  `index.sparse=false`.

### Full-corpus live chunking tuning (2026-12-26, Cohere Nano Q8_0, earshot VAD)

92 saved recordings (1349.9 s total, median 8.9 s, max 101.8 s; 3542 reference words).
Reference = whole-clip batch decode (`-f --json`); live profiles scored via
`--bench-live --json` on the same Vulkan build, filler words stripped in WER
normalization. Decodes are deterministic for identical chunk boundaries (0/92
text diffs between solo and subset-seeded runs of the same profile). Key acoustic
finding: earshot confirmed pauses (post 30 ms pad, 100 ms min silence, NEG threshold
0.35) have max **0.788 s** on this mic (~4.7/min ≥0.5 s, 0 ≥0.8 s), and Silero also
maxes out around 0.87 s — so a 1.5 s pause threshold never cuts mid-recording and
only chunk length / hard-cut placement drive live behavior. Chosen default:
`12/25/2.5` target/max/min, `pause=1.5`, hard-cut lookback `3 s`.

| Live profile (target/max/min, pause, lookback) | Corpus WER vs whole-clip | Macro WER | Files >10% WER | Trailing "Thank you." | Chunks (avg s) | Non-exact hard cuts / non-final | Release mean / p95 / max (s) | Stale max (s) | Max backlog (s) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 6/10/2.5, pause 1.5 (previous default) | 2.67% | 1.84% | 5 | 2 | 185 (7.30) | 93/93 (100%, all exact 10 s) | 0.398 / 0.618 / 1.841 | 1.841 | 0.35 |
| 6/12/2.5, pause 1.5, no lookback | 2.03% | 1.11% | 2 | 1 (0.11 s tail) | 160 (8.44) | 68/68 (100%) | 0.488 / 0.849 / 0.979 | 1.024 | 0.75 |
| 6/15/2.5, pause 1.5, no lookback | 1.52% | 0.88% | 2 | 1 (0.60 s tail) | 143 (9.44) | 51/51 (100%) | 0.513 / 0.948 / 1.422 | 1.422 | 0.31 |
| 6/20/2.5, pause 1.5, lookback 0 | 0.92% | — | 0 | 0 | 126 (10.71) | 34/34 (100%) | 0.540 / 1.102 / 1.245 | 1.572 | 0.00 |
| 6/20/2.5, pause 1.5, lookback 3 | 1.10% | 0.45% | 0 | 0 | 126 (10.71) | 0/34 blind hard cuts; snapped to pauses | 0.578 / 1.041 / 1.205 | 1.475 | 0.00 |
| **12/25/2.5, pause 1.5, lookback 3 (chosen)** | **0.39%** | **0.10%** | **0** | **0** | **113 (11.95)** | **2/21 near max; rest at pauses** | **0.661 / 1.327 / 1.568** | **1.593** | **0.00** |
| 6/25/2.5, pause 1.5, lookback 0 (+ tail fix) | 0.42% | — | 0 | 0 | 112 | 20/20 | — (subset run) | — | — |
| 6/30/2.5, pause 1.5, lookback 3 (exploratory) | 0.34% | — | 0 | 0 | 107 | — | — (parallel subset run; beyond UI max 25) | — | — |

Note: `target` does not affect eager live cuts (only `min/max/pause/lookback` do).
The 20 s and 25 s rows were benchmarked with `target=6`; `target=12` is set as the
default so the displayed target sits sensibly between min (2.5 s) and max (25 s).

Why `max=25` + 3 s lookback beats lower `pause` or larger `max`: Cohere Nano is a
native long-form model, so fewer, longer chunks converge to whole-clip accuracy
(total decode also drops 94.2 → 88.8 s). Lowering `pause` to 0.5–0.7 s would cut on
ordinary breaths/short pauses (~3–5/min), contradicting the user's "less aggressive,
~1.5 s silence" preference; with lookback 3 s, cuts still happen near 25 s (median
~24.1 s) but at real pause midpoints instead of mid-word, and tails left to release
decode cleanly. `max=30` gains only 0.06 pp WER while pushing chunks toward the
30–40 s degradation zone and requiring a wider UI clamp. `pause` stays 1.5 s (user
preference; keeps user's `earshot` backend untouched).

## Benchmark notes (2026-12-25, RX 580 Vulkan, clip 152.83 s)

Cohere Transcribe 2 Nano (Q8_0) and Qwen3-ASR 0.6B (Q8_0) are the two downloaded
models; Qwen3-ASR 1.7B is not downloaded. `--bench-live` numbers are simulated
real-time (feed as fast as decode, simulated clock); `-f --repeat` numbers are
wall-clock batch runs. The metric that matters for this fork is **release-to-text**
(`finish_after_release_secs`, the post-release tail) and keeping spoken text fresh
(`max_stale_secs`); total compute is secondary.

| Model / path                                                                  | Chunks | Total decode            | Speed         | Max backlog | Max stale   | Release → text          |
| ----------------------------------------------------------------------------- | ------ | ----------------------- | ------------- | ----------- | ----------- | ----------------------- |
| Cohere Nano, whole-clip batch (upstream `LiveDecode::None`)                   | 1      | 7.44 s                  | 20.5× RT      | —           | —           | 7.44 s (grows linearly) |
| Cohere Nano, live `6/10/2.5` (current default, 1 s early pause)               | 22     | 11.05 s                 | 13.8× RT      | 0.0 s       | 0.73 s      | **0.25 s**              |
| Cohere Nano, live `8/12/4` (1 s early pause, tried)                           | 18     | 10.22 s                 | 15.0× RT      | 0.0 s       | 0.85 s      | 0.24 s                  |
| Cohere Nano, live `4/7/1.5` (previous default `54d4922e`, 300 ms early pause) | 49     | 14.01–14.57 s           | 10.5–10.9× RT | 0.0 s       | 0.53–0.55 s | 0.22–0.23 s             |
| Cohere Nano, live `10/15/10` (`83ad49b8`, rejected)                           | 14     | 8.76 s                  | 17.5× RT      | 0.0 s       | 0.90 s      | 0.22 s (≤ ~0.8 s worst) |
| Cohere Nano, forced live `10/15/5`                                            | 23     | 10.22 s                 | 15.0× RT      | 0.0 s       | 0.62 s      | 0.42 s                  |
| Cohere Nano, forced live `8/12/8`                                             | 18     | 9.48 s                  | 16.1× RT      | 0.0 s       | 0.74 s      | 0.23 s                  |
| Cohere Nano, forced live `15/20/15`                                           | 10     | 8.17 s                  | 18.7× RT      | 0.0 s       | 1.19 s      | 0.22 s                  |
| Cohere Nano, forced live `20/25/20`                                           | 8      | 7.80 s                  | 19.6× RT      | 0.0 s       | 1.26 s      | 0.22 s                  |
| Cohere Nano, forced live `30/40/30`                                           | 5      | 7.91 s                  | 19.3× RT      | 0.0 s       | 2.27 s      | 0.99 s                  |
| Qwen3-ASR 0.6B, live `4/7/1.5` (previous default)                             | 49     | 31.93 s (re-run 33.8 s) | 4.8× RT       | 0.0–0.25 s  | 1.31–1.71 s | 0.48 s                  |
| Qwen3-ASR 0.6B, forced live `10/15/10`                                        | 14     | 23.13 s                 | 6.6× RT       | 0.0 s       | 2.27 s      | 0.48 s                  |
| Qwen3-ASR 0.6B, forced live `15/20/15`                                        | 10     | 21.41 s                 | 7.1× RT       | 0.0 s       | 3.22 s      | 0.50 s                  |
| Qwen3-ASR 0.6B, batch chunked (`-f`)                                          | —      | 18.68 s (best of 3)     | 8.2× RT       | —           | —           | 18.68 s                 |

- Why `LIVE` wins for release-to-text: the post-release tail is small (only the last
  pending chunk, ≤ max, is decoded after release), and cuts land at pauses during
  speech so the bulk of a long recording decodes before release. The original
  4/7/1.5 s profile with a 300 ms early-pause threshold cut at nearly every breath
  pause (49 chunks on the 153 s clip, avg ~3 s) and split a sentence whenever the
  speaker paused briefly; Cohere's accuracy on those short fragments was worse. Moving
  to 6/10/2.5 s with a 1 s early-pause threshold halves the chunk count (22) and keeps
  the same ~0.25 s release-to-text and ~0.73 s max stale. That 22-chunk row was
  measured with the 1 s threshold; the default is now a configurable 1.5 s pause
  (Settings → Advanced → Transcription), which on the same clip means no pause cut
  reaches the threshold and chunks are the 10 s hard cuts. `10/15/10` was rejected
  earlier because a short sentence followed by a 3 s pause waited until 10 s
  accumulated; the current default cuts at 1.5 s of silence once 2.5 s has accumulated.
- Cohere "Thank you." fix (2026-12-26): real recordings that used to end in
  "Thank you." (`handy-1798277734/145/981/719/21534.wav`) had a 0.15–0.3 s
  silence-only final chunk cut off by the eager pause rule, which Cohere decoded as
  "Thank you." / "Okay.". Dropping a speechless tail after a cut removes it; re-running
  those recordings with the new build gives no "Thank you." and cleaner transcripts
  (e.g. 41.9 s recording: 10 → 6 chunks, release 0.41 s; 21.9 s recording: 8 → 3
  chunks, release 0.29 s).
- Real-world app logs (Cohere Nano, old `LIVE`, 2026-12-25 22:52–22:56): transcription
  finalized in 0.50 s for 31.26 s of audio, 0.63 s for 43.33 s, and 0.16 s for 50.22 s
  — the bulk of a long recording decodes during speech.
- Chunked Cohere / live Qwen transcripts retain filler words ("uh/um") that the Cohere
  whole-clip run drops; word-level difference vs whole-clip ≈ 7.5 % (chunked Cohere)
  and ≈ 11.6 % (live Qwen), mostly fillers/punctuation, no obvious content errors.

## Upstream merge playbook

1. Ensure `git status` is clean; commit fork work on `debug-overlay`.
2. `git fetch upstream`; `git checkout main`; `git merge --ff-only upstream/main`
   (or reset `main` to `upstream/main`); optionally `git push origin main`.
3. `git checkout debug-overlay`; `git merge main` (merge, not rebase: the branch is
   pushed and built by CI). Resolve conflicts.
4. Expect conflicts in fork-touched upstream files: `.cargo/config.toml`,
   `src-tauri/src/{actions,cli,clipboard,lib,overlay,settings}.rs`,
   `src-tauri/capabilities/default.json`,
   `src-tauri/src/audio_toolkit/chunking.rs`,
   `src-tauri/src/managers/{audio,transcription}.rs`,
   `src-tauri/src/managers/transcription/{chunked,live,debug,bench,policy}.rs`,
   `src-tauri/src/shortcut/mod.rs`, `src/components/settings/ShowOverlay.tsx`,
   `src/components/settings/general/GeneralSettings.tsx`,
   `src/i18n/locales/{en,zh}/translation.json`, `vite.config.ts`,
   `src/overlay/{DebugOverlay.tsx,RecordingOverlay.tsx,RecordingOverlay.css}`,
   `src/bindings.ts`. Fork-only files (`bench.rs`, `pasteboard.rs`,
   `src/pasteboard/*`, `commit-build.yml`,
   `scripts/handy-gh-build.ps1`, this file) should merge cleanly. Note `policy.rs` is
   an upstream file that the fork now edits (long-form models also live-chunk).
5. After merging: run `bun run lint`, `bun run check:translations`,
   `bun run format:check`, `cargo fmt --check` / `cargo clippy` as applicable; rebuild
   (`bun run tauri build --no-bundle`); re-run a `--bench-live` sanity check; update
   this ledger (new baseline hash, any conflict notes).
6. Watch upstream commits for Windows path hazards (reserved DOS names such as
   `sponsor-images/com2.png`, added in upstream `1726a6d5`) and for changes to
   `policy.rs` / `chunking.rs` / `live.rs` that the local debug-overlay features hook
   into.

## Experiment branch `chunk-exp` — chunking aggressiveness × overlap (2026-12-28)

**Full report:** [`docs/chunk-overlap-experiments.md`](docs/chunk-overlap-experiments.md)
(pause statistics, aggressiveness sweep, overlap grid, full-corpus confirmations,
shipped presets, data paths and reproduction commands).

Started on side branch `chunk-exp` from `debug-overlay` `cfd2c678` (commit
`c5f242d0`, merged into `debug-overlay` and deleted afterwards; isolated worktree
`D:\8G_Project\handy-chunk-exp` removed). The harness landed on `debug-overlay`; the
production overlap path and presets are described below.

**Harness additions (`bench.rs`, `cli.rs`, `lib.rs`, `transcription.rs`):**

- `--bench-corpus DIR --bench-out JSONL --bench-configs JSON`: loads the model once
  (cold load ~19 s otherwise), appends one JSON row per (file, config), resumable
  (existing rows skipped), `--bench-min-secs N` filters, `--bench-chunk-texts` keeps
  per-chunk transcripts. `--bench-vad-only` dumps per-file VAD speech/pause stats
  without loading the model.
- Overlap (`--overlap-prev/--overlap-next SECS`, or `overlap_prev/overlap_next` in
  matrix configs): decode input of chunk i is
  `[start_i - prev, end_i + next]` (next clamped to the next chunk, never into a
  dropped trailing tail). Next lookahead delays that chunk's decode until the
  lookahead audio is recorded (`ready_at = max(emitted_at, min(release, input_end))`),
  so `max_stale` includes the lookahead wait while `finish_after_release` mostly does
  not (last chunk has no next).
- Stitching: Cohere Transcribe 2 returns word timestamps (`transcript.words`,
  `TimestampKind::Auto` resolves to `WORD`; `max_timestamp_kind = WORD`). Each word is
  assigned to the chunk whose core span `[start, end)` contains its midpoint, so
  overlapped audio is decoded twice for context but emitted once and does not depend
  on the two decodes agreeing. Chunks with empty text (silence) are skipped; text
  suffix/prefix dedupe remains as fallback for models without word times (not used on
  Cohere; never triggered on the final grid).
- `ChunkProfile` and chunker cuts are unchanged: overlap is decode-input only.

**Corpus:** 195 saved recordings (prod profile) hardlinked to a frozen snapshot,
3534 s / 58.9 min total, 9281 reference words, 8 CJK-containing files. Reference =
whole-clip batch decode (`tm.transcribe`, same as `-f`). WER = word-level (CJK chars
count as tokens), punctuation/case stripped, universal + English fillers stripped.
Model: Cohere Transcribe 2 Nano Q8_0, Vulkan (RX 580), earshot VAD, settings copy in
an isolated `APPDATA`.

**Pause statistics (earshot VAD, `speech_segments` as the chunker sees them):**

- 859 speech segments: median 2.76 s, mean 3.63 s, p90 7.44 s, p95 9.92 s, max
  60.8 s (one 82 s clip is two segments).
- 664 pauses: median 0.40 s, mean 0.41 s, p90 0.69 s, p95 0.72 s, max 0.79 s (+ one
  1.64 s outlier). Histogram: 0.1–0.2 s 15.5 %, 0.2–0.3 s 15.7 %, 0.3–0.4 s 15.2 %,
  0.4–0.5 s 12.3 %, 0.5–0.7 s 31.5 %, 0.7–1.0 s 7.2 %, 1.0–1.5 s 0, ≥1.5 s 1.
- Counts: ≥0.3 s 441 (7.5/min, 116 files), ≥0.4 s 340 (5.8/min), ≥0.5 s 258
  (4.4/min, 98 files), ≥0.7 s 49 (0.83/min, 29 files), ≥1.0 s 1, ≥1.5 s 1.
- 61 recordings have no pauses at all; leading silence mean 0.34 s (max 1.38 s),
  trailing silence mean 0.07 s. A pause threshold of 1.0 s (current default) never
  fires on this corpus; 0.5 s fires ~4.4×/min, 0.3 s ~7.5×/min.

**Full-corpus aggressiveness sweep (195 files, no overlap):**

| Config (target/max/min, pause, lookback, soft) | WER% | macro% | >10% | exact | chunks | decode s | release mean/p95/max (s) | stale p95/max (s) | backlog |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A 4/7/1.5 p0.3 hard | 3.26 | 2.52 | 12 | 110 | 980 | 334.9 | 0.33/0.52/1.03 | 0.62/1.03 | 0.28 |
| A 4/7/1.5 p0.3 soft40 | 2.51 | 2.04 | 11 | 121 | 840 | 309.9 | 0.39/0.84/1.40 | 0.98/2.50 | 0.00 |
| B 6/10/2.5 p0.5 hard | 2.86 | 2.16 | 12 | 115 | 698 | 292.5 | 0.37/0.64/1.85 | 0.78/1.88 | 0.19 |
| B 6/10/2.5 p0.5 soft40 | 2.37 | 1.80 | 11 | 126 | 628 | 277.2 | 0.42/0.86/1.62 | 1.10/2.48 | 0.00 |
| **C 12/25/2.5 p1.0 soft40 (current)** | **0.81** | **0.40** | **2** | **167** | **267** | **217.2** | **0.65/1.35/1.63** | **1.67/2.48** | **1.34** |
| D 12/25/2.5 p1.5 hard | 0.80 | 0.25 | 0 | 169 | 266 | 216.5 | 0.64/1.27/1.49 | 1.49/1.79 | 0.84 |

English-only WER: A 3.16, A_soft 2.40, B 2.74, B_soft 2.23, C 0.70, D 0.79 %.
Release on multi-chunk files only: C 0.79 mean / p95 1.50 / max 1.63; D 0.78 / 1.38 /
1.42; B 0.38 / 0.62 / 1.85; A 0.34 / 0.51 / 1.03.

**Overlap grid (21 files ≥40 s, 1536 s audio; WER% on this subset):**

| Profile | none | prev 0.5 | prev 1 | prev 2 | next 0.5 | next 1 | next 2 | both 0.5 | both 1 | both 2 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A 4/7/1.5 p0.3 | 3.29 | 2.71 | 3.18 | 2.44 | 3.15 | 2.69 | 2.76 | 2.69 | 3.01 | **2.04** |
| B 6/10/2.5 p0.5 | 2.85 | 2.74 | 2.44 | 2.55 | 2.71 | 2.71 | 2.41 | 2.39 | **2.13** | 2.16 |
| C 12/25/2.5 p1.0 soft40 | 1.11 | 1.25 | 1.55 | 1.21 | 1.25 | 1.23 | 0.97 | 1.37 | 1.58 | 1.09 |

Latency on the subset: prev-only keeps `stale` identical to the base (0.59/0.61 A,
0.73/0.74 B, 2.15/2.32 C) and adds ~2–26 % decode time; next lookahead adds `N` s of
staleness (A_next1 1.49/1.61, B_next2 2.76/2.82, C_next2 3.57/3.61) and ~8–40 % decode
time; release changes little (last chunk has no lookahead). For C, overlap is noise to
slightly negative (1.11 % base; best next2 0.97 %).

**Full-corpus confirmation of best overlap combos:**

| Config | WER% | macro% | >10% | exact | decode s | release mean/p95/max | stale p95/max | English WER% |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A_both2 | 2.66 | 2.23 | 8 | 126 | 445.4 | 0.46/0.80/1.17 | 2.59/2.77 | 2.04 |
| B_prev1 | 2.48 | 1.76 | 4 | 121 | 282.8 | 0.36/0.58/0.70 | 0.72/0.83 | 2.27 |
| B_both1 | 2.25 | 1.55 | 4 | 130 | 308.8 | 0.37/0.60/0.76 | 1.53/1.80 | 2.01 |

**Conclusions:**

- Overlap helps aggressive chunking modestly (A/B: −0.4 to −0.7 pp corpus WER, tail
  files >10 % WER 12 → 4–8, exact files +10–15), but does not close the gap to the
  current 12/25/2.5 profile (0.81 %): even the best aggressive+overlap combo stays
  ~2.0–2.5 %.
- `prev` overlap is the efficient part (no staleness cost, small decode cost, most of
  the gain); `next` lookahead buys little extra accuracy and adds `N` s of staleness
  plus decode time. Text-stitch fallback is fragile; word timestamps are what make
  overlap usable.
- Current C/D is still the accuracy pick (0.8 %, 0 files >10 % WER for D). If
  release-to-text latency is prioritized over ~1.2 pp WER, `B + prev1` gives release
  0.36/0.58/0.70 s (vs 0.65/1.35/1.63) with no freshness penalty; `B_both1` trades
  1.5–1.8 s staleness for 2.25 % WER.
- Raw data: `D:\BuildTools\Cache\chunk-exp\results\{vad,full,overlap}.jsonl`,
  summaries `*_summary.json` / `*_score.txt`; scripts in
  `D:\BuildTools\Cache\chunk-exp\scripts\`; matrices in
  `D:\BuildTools\Cache\chunk-exp\matrix_*.json`.
- Reproduce: build worktree (`bun run tauri build --no-bundle`), copy exe + runtime
  DLLs, run with `APPDATA=<isolated copy>`:
  `handy-exp.exe --bench-corpus <corpus> --bench-out results/full.jsonl --bench-configs matrix_profiles.json`
  (`--bench-vad-only` for pause stats; `--bench-min-secs 40` for the overlap subset).

### Live chunk overlap + chunking strategy presets (2026-12-28, merged from `chunk-exp`)

Implements the experiment's useful strategies in the real live path and exposes them in
the UI. Defaults are unchanged (overlap off; the accuracy-first profile is still
`12/25/2.5`, pause 1.0 s, soft max 40 s), so existing users see no behavior change
until they pick a preset or move a slider.

- **Settings** (`settings.rs`): `live_chunk_overlap_prev_secs` and
  `live_chunk_overlap_next_secs` (default 0, clamped 0..=3 s;
  `LIVE_CHUNK_OVERLAP_PREV_SECS` / `LIVE_CHUNK_OVERLAP_NEXT_SECS`), read through
  `AppSettings::live_chunk_overlap() -> OverlapSpec`. Commands
  `change_live_chunk_overlap_prev_setting` / `change_live_chunk_overlap_next_setting`
  (`shortcut/mod.rs`, registered in `lib.rs`), wired in `bindings.ts` and
  `settingsStore.ts`.
- **Overlap module** (`managers/transcription/overlap.rs`, new): `OverlapSpec`,
  `OverlapAssembler` (live rolling audio buffer + queued chunks: `prev` samples from
  the previous chunk's tail, `next` samples of lookahead appended once recorded, and
  on `finish` clamped to the end of the last chunk so a dropped trailing silence is
  never appended), `core_text` (per-chunk preview text from word times), and
  `stitch_transcripts` (word-timestamp assignment to each chunk's core span; text
  suffix/prefix fallback when a non-empty chunk has no word times). Shared by the live
  path and `bench.rs`.
- **Live path** (`chunked.rs`, `live.rs`, `transcription.rs`): `ChunkedDecode` now
  takes `ChunkSettings { profile, overlap }` (live passes `settings.live_chunk_overlap()`,
  batch `decode_clip` passes zero), feeds `OverlapAssembler` per push, decodes each
  `OverlapChunk` (input = prev + core + lookahead), reports core spans to the debug
  overlay and previews `core_text`, and returns `ChunkSpans { cores, inputs, overlapped }`.
  `join_chunked` stitches overlapped runs (`overlap::stitch_transcripts`) and keeps
  `join_chunks` for plain runs. Next-chunk lookahead delays that chunk's decode until
  the lookahead audio is recorded (simulated in bench as `ready_at`), so `max_stale`
  grows by ~`next` seconds while `finish_after_release` does not.
- **UI** (`ChunkTiming.tsx`): a "Chunking Strategy" `Dropdown` above the existing
  sliders with presets derived from the settings (matching values select the preset;
  changing any slider shows `Custom`), plus two overlap `Slider`s with hover tooltips
  (`descriptionMode="tooltip"`). Preset values:
  - Accuracy First (default): 12/25/2.5, pause 1.0, overlap 0/0 — 0.81 % WER,
    release 0.65/1.35/1.63 s (mean/p95/max), stale p95 1.67 s.
  - Balanced + Context Before: 6/10/2.5, pause 0.5, prev 1 s — 2.23 % WER, release
    0.42/0.83/1.39 s, stale 1.08/2.44 s, decode 277 s.
  - Fast + Context Both Sides: 6/10/2.5, pause 0.5, prev 1 s + next 1 s — 2.12 % WER,
    release 0.44/0.89/1.39 s, stale 1.85/3.34 s, decode 311 s.
  - Fastest: 4/7/1.5, pause 0.3, overlap 0/0 — 2.51 % WER (soft-max 40 s as live for
    long-form models), release 0.39/0.84/1.40 s, stale 0.98/2.50 s.
  All four measured on the 195-recording corpus, Cohere Nano Q8_0, Vulkan, earshot
  (`results/full.jsonl`, configs `C_12-25-2.5_p1.0_soft40`, `B_soft40_prev1`,
  `B_soft40_both1`, `A_4-7-1.5_p0.3_soft40`). Overlap on the accuracy-first profile
  does not help (`C_next2` 0.78 %, `C_both2` 0.78 %, `D_both2` 0.82 % vs 0.80–0.81 %)
  while adding 1.8–3 s of staleness and decode time, so its defaults stay 0.
- **i18n**: `settings.advanced.chunkTiming.{preset,overlapPrev,overlapNext}` in `en`
  and `zh` (translated), English fallback in the other 27 locales; prettier-formatted.
- **Verification**: `--bench-live-native` drives the real `ChunkedDecode` path over a
  WAV (same cuts/overlap/stitching as a live recording) so its output can be compared
  with the simulated `--bench-live`; unit tests cover `OverlapAssembler` (prev/next
  spans, release clamp, dropped tail, zero overlap), timestamp/text stitching,
  `core_text`, and the new settings clamp.
