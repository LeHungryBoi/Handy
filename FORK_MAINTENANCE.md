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

| Ref                                           | Meaning                                                                                                                                                                                                                                  |
| --------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `upstream`                                    | `https://github.com/cjpais/handy`                                                                                                                                                                                                        |
| `origin`                                      | `https://github.com/LeHungryBoi/Handy` (fork)                                                                                                                                                                                            |
| `main`                                        | Clean mirror of `upstream/main`; fork baseline is `cbde284e`                                                                                                                                                                             |
| `debug-overlay`                               | Active development branch; 8 fork commits on top of `cbde284e`; pushed to `origin/debug-overlay`                                                                                                                                         |
| `cold-load-fix` (on `origin`, tip `61c3282f`) | Experimental cold-load / "keep live timelines up across model load and batch-only models" work. Committed (`d1ab6a00`, `61c3282f`) then reverted out of `debug-overlay`; kept only on this side branch. **Not** part of `debug-overlay`. |

## Fork commits on `debug-overlay` (newest first)

Baseline: `cbde284e` = `upstream/main` at fork point.

| Commit     | Subject                                                                                | What it does / why                                                                                                                                                                                                                                                                                                     | Main files                                                                                                                                                                                                                                                     |
| ---------- | -------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| this file  | `docs: add FORK_MAINTENANCE.md ledger for fork changes`                                | Documents fork changes so agents can get up to speed after upstream pulls.                                                                                                                                                                                                                                             | `FORK_MAINTENANCE.md`                                                                                                                                                                                                                                          |
| `615abafb` | `ci: checkout manually so the reserved COM2 sponsor image stays out of the worktree`   | Replaces `actions/checkout` in the fork CI with a manual `git init` + sparse checkout (`/*`, `!/sponsor-images/`) + `core.protectNTFS=false`. Upstream added `sponsor-images/com2.png` (`1726a6d5`); `COM2` is a reserved DOS device name, so checkout on Windows fails with `invalid path 'sponsor-images/com2.png'`. | `.github/workflows/commit-build.yml`                                                                                                                                                                                                                           |
| `c40e33d6` | `ci: skip sponsor-images on Windows checkout; com2.png is a reserved device name`      | First sparse-checkout attempt using the checkout action's `sparse-checkout` input (kept for history; superseded by `615abafb`).                                                                                                                                                                                        | `.github/workflows/commit-build.yml`                                                                                                                                                                                                                           |
| `4fe3277d` | `ci: build Windows handy.exe per commit with downloadable artifacts`                   | Adds the per-commit Windows build workflow (artifact `handy-win64-<sha7>`) and `scripts/handy-gh-build.ps1`.                                                                                                                                                                                                           | `.github/workflows/commit-build.yml`, `scripts/handy-gh-build.ps1`                                                                                                                                                                                             |
| `edd61dd9` | `feat(overlay): add debug_minimal overlay style`                                       | Adds `overlay_style = debug_minimal` ("Debug · Minimal"): only the speech-gated timeline + raw sliding window + per-chunk decode-time bars; drops thresholds/VAD rows, notes, chunk list; overlay height 300 instead of 460.                                                                                           | `src-tauri/src/overlay.rs`, `settings.rs`, `shortcut/mod.rs`, `actions.rs`, `transcription.rs`, `transcription/debug.rs`, `src/overlay/DebugOverlay.tsx`, `RecordingOverlay.tsx`, `RecordingOverlay.css`, `ShowOverlay.tsx`, `bindings.ts`, en/zh translations |
| `f58ba2ba` | `fix(debug): align waveform buckets to exact speech-sample positions`                  | Debug waveform buckets line up with speech-gated samples.                                                                                                                                                                                                                                                              | `src-tauri/src/managers/transcription/debug.rs`                                                                                                                                                                                                                |
| `14086c68` | `fix(debug): stop worker ticks being starved by audio-tick and chunk-event throttling` | Debug tick emission no longer starved by audio ticks / chunk events.                                                                                                                                                                                                                                                   | `transcription/chunked.rs`, `transcription/debug.rs`                                                                                                                                                                                                           |
| `0ef89194` | `fix(live): hand router to a new session when a previous worker is still active`       | Stream router rebinding fix across sessions.                                                                                                                                                                                                                                                                           | `transcription.rs`, `debug.rs`, `RecordingOverlay.tsx`                                                                                                                                                                                                         |
| `102936d2` | `local: debug overlay, eager live chunking, live-chunk benchmark`                      | Base feature commit: debug overlay + `DecodeDebugEvent`/`DebugReporter`/`AudioClock`, eager live chunk profile (`ChunkProfile::LIVE`), headless benchmark CLI (`--bench-live`, `--chunk-secs`, `bench.rs`, `-f` etc.), `.cargo/config.toml` `/utf-8` flag for MSVC on ANSI codepages.                                  | 23 files across `src-tauri/src/` and `src/overlay/`, `.cargo/config.toml`                                                                                                                                                                                      |

## Feature areas — where to look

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
  decode).
- Contract: top track = speech-gated timeline (`recorded_secs`, `waveform`, chunks'
  `gated_start_secs`/`gated_end_secs`, `cut_secs`); bottom = raw sliding window
  (`raw_recorded_secs`, `window_waveform`, `window_vad`, `window_bucket_secs`,
  `window_secs`) from `AudioClock`'s own real-time VAD. Chunker exposes `probs()` and
  `frame_peaks()`.
- Minimal variant (`DebugOverlay.tsx` prop `variant: "detailed" | "minimal"`): two
  timelines only, plus the `.dbg-decode` row of per-chunk decode-time bars. The bar
  row filters out `state === "planned"` chunks, so batch-only models show an empty
  decode row.
- Routing policy in `src-tauri/src/managers/transcription/policy.rs`:
  `live_decode` → `Stream` if streaming; `Chunked` if `long_form_chunking` ON **and**
  model `long_form == false`; otherwise `None` (nothing until release, then batch).
  `batch_decode` → `Chunked` under the same condition, else `Whole`.
  In the vendored `transcribe-cpp 0.6.0`, Cohere (`cohere`, `cohere_v2`), Whisper and
  `gigaam` advertise `LONG_FORM = true`; `qwen3_asr`, `parakeet`, etc. do not.

### Eager live chunking

- `src-tauri/src/audio_toolkit/chunking.rs`: `ChunkProfile::BATCH` = 30/40/5 s
  (`eager: false`), `ChunkProfile::LIVE` = 4/7/1.5 s (`eager: true`),
  `ChunkProfile::from_secs(target, max, min)` always eager.
- Eager cut rules (`Chunker::push_eager`): score per frame; cut at the trailing
  confirmed pause (midpoint) once `pending >= min` and either `pending >= target` or
  the gap is `>= EAGER_PAUSE_SAMPLES` (300 ms); otherwise hard-cut at `start + max`
  when `pending >= max`. `finish()` emits the remaining tail as the last chunk.
- `thresholds(profile)` feeds the overlay; `bench_live_chunked` uses the same chunker.

### Headless CLI and benchmark

- `src-tauri/src/cli.rs`, `src-tauri/src/lib.rs` (`run_headless_transcription`),
  `src-tauri/src/managers/transcription/bench.rs`.
- Headless flags run as their own instance (single-instance forwarding is skipped):
  `-f/--transcribe-file WAV`, `--model ID`, `--device-index N`, `--list-devices`,
  `--list-models`, `--repeat N`, `--bench-live`, `--chunk-secs TARGET,MAX,MIN`,
  `--json`. Stdout is clean; logs go to stderr.
- `-f` without `--bench-live` runs the batch path (`batch_decode` → `Whole` for
  long-form models, `Chunked` otherwise). `--bench-live` simulates the live eager
  chunked path with a simulated clock and does **not** consult `live_decode` policy
  (so it can force live chunking on a long-form model).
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
- Dev data dir uses `APPDATA=D:\IDE\UserData\AppData\Roaming`; normal profile is
  `C:\Users\fatty\AppData\Roaming\com.pais.handy`.
- Windows sparse-checkout gotcha: the local repo excludes `sponsor-images/` (via
  `.git/info/sparse-checkout`: `/*` and `!/sponsor-images/`) and keeps
  `sponsor-images/com2.png` in the index as a skip-worktree entry added with
  `git -c core.protectNTFS=false update-index --add --cacheinfo ...`. Do not
  `git read-tree`/`git reset` carelessly: plain `git reset` fails with
  `invalid path 'sponsor-images/com2.png'` and can empty the index. If `git status`
  shows a bogus staged deletion on an otherwise clean tree, rebuild the index:
  backup `.git/index`, `git reset --hard HEAD`, re-add the skip-worktree
  `sponsor-images/com2.png` entry (with `core.protectNTFS=false`), verify
  `git status` is clean.

## Benchmark notes (2026-12-25, RX 580 Vulkan, clip 152.83 s)

Cohere Transcribe 2 Nano (Q8_0) and Qwen3-ASR 0.6B (Q8_0) are the two downloaded models;
Qwen3-ASR 1.7B is not downloaded. `--bench-live` numbers are simulated real-time
(feed as fast as decode); `-f --repeat` numbers are wall-clock batch runs.

| Model / path                                   | Chunks | Total decode | Speed    | Max backlog | Max stale | Release → text         |
| ---------------------------------------------- | ------ | ------------ | -------- | ----------- | --------- | ---------------------- |
| Cohere Nano, whole-clip batch (current policy) | 1      | 7.44 s       | 20.5× RT | —           | —         | **7.44 s**             |
| Cohere Nano, forced live 4/7/1.5 (LIVE)        | 49     | 14.01 s      | 10.9× RT | 0.0 s       | 0.53 s    | 0.22 s                 |
| Cohere Nano, forced live 10/15/10              | 14     | 8.76 s       | 17.5× RT | 0.0 s       | 0.90 s    | 0.22 s (worst ≈ 0.8 s) |
| Cohere Nano, forced live 15/20/15              | 10     | 8.17 s       | 18.7× RT | 0.0 s       | 1.19 s    | 0.22 s                 |
| Cohere Nano, forced live 20/25/20              | 8      | 7.80 s       | 19.6× RT | 0.0 s       | 1.26 s    | 0.22 s                 |
| Cohere Nano, forced live 30/40/30              | 5      | 7.91 s       | 19.3× RT | 0.0 s       | 2.27 s    | 0.99 s                 |
| Qwen3-ASR 0.6B, live 4/7/1.5 (current policy)  | 49     | 31.93 s      | 4.8× RT  | 0.0 s       | 1.31 s    | 0.48 s                 |
| Qwen3-ASR 0.6B, live 10/15/10                  | 14     | 23.13 s      | 6.6× RT  | 0.0 s       | 2.27 s    | 0.48 s                 |
| Qwen3-ASR 0.6B, live 15/20/15                  | 10     | 21.41 s      | 7.1× RT  | 0.0 s       | 3.22 s    | 0.50 s                 |
| Qwen3-ASR 0.6B, batch chunked (`-f`)           | —      | 18.68 s      | 8.2× RT  | —           | —         | 18.68 s                |

- Cohere is the faster engine (≈20.5× RT whole-clip, ≈17–19× RT chunked) but the policy
  routes `LONG_FORM=true` models to `LiveDecode::None`, so all 7.44 s happen after
  release. Routing long-form, non-streaming models to live chunking with a long
  profile (e.g. `10/15/10` or `15/20/15`) would cut release wait to ~0.2 s typical
  (≤ ~0.8–1.1 s worst) for +10–18 % total compute and pause-aligned cuts (no chunk hit
  the max hard cap on the clip). **Not implemented yet**; the experiment used
  `--bench-live --chunk-secs` with `--model`.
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
   `src-tauri/src/{actions,cli,lib,overlay,settings}.rs`,
   `src-tauri/src/managers/{audio,transcription}.rs`,
   `src-tauri/src/managers/transcription/{chunked,live,debug}.rs`,
   `src-tauri/src/shortcut/mod.rs`, `src/components/settings/ShowOverlay.tsx`,
   `src/i18n/locales/{en,zh}/translation.json`,
   `src/overlay/{DebugOverlay.tsx,RecordingOverlay.tsx,RecordingOverlay.css}`,
   `src/bindings.ts`. Fork-only files (`bench.rs`, `commit-build.yml`,
   `scripts/handy-gh-build.ps1`, this file) should merge cleanly.
5. After merging: run `bun run lint`, `bun run check:translations`,
   `bun run format:check`, `cargo fmt --check` / `cargo clippy` as applicable; rebuild
   (`bun run tauri build --no-bundle`); re-run a `--bench-live` sanity check; update
   this ledger (new baseline hash, any conflict notes).
6. Watch upstream commits for Windows path hazards (reserved DOS names such as
   `sponsor-images/com2.png`, added in upstream `1726a6d5`) and for changes to
   `policy.rs` / `chunking.rs` / `live.rs` that the local debug-overlay features hook
   into.
