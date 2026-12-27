# Design Notes — Handy

Project design decisions and counter examples (what not to do, and why). Fork UI
work should follow these alongside `AGENTS.md` and `FORK_MAINTENANCE.md`.

## Counter design examples

Patterns to avoid, kept here as concrete reminders when editing UI.

### Counter example 1: Explanatory prose in compact utility chrome

**Bad (shipped in the first pasteboard picker, later removed):**

In the top header of Handy's 420px-wide pasteboard popup, directly under the title
`Handy Pasteboard`:

> Recent transcripts from this session. Pick one to type it into the app you were in.

(Chinese: `本次会话中的最近转录。选择一条即可输入到之前的应用中。`, i18n key
`pasteboard.subtitle`.)

**Why it was wrong:**

- **It is a developer's explanation, not a UI label.** "Session" lifetime and how
  selection is delivered are implementation/behavior contracts written for someone
  reasoning about the feature. They belong in a code comment (they already are, in
  `src-tauri/src/pasteboard.rs`'s module doc comment) and in design notes, not as
  permanent text in the window header.
- **It crowds small-window chrome.** A transient picker opened next to the text
  caret should be mostly list, not a paragraph explaining itself on every open.
- **It duplicates context already carried elsewhere.** The title labels what the
  window is; the empty state explains what to do when there are no items yet; the
  footer already gives the short action hint (`Click a transcript, or press Enter,
to type it into your previous app.`). A second prose sentence near the top is noise.

**Better pattern:**

- Header chrome carries a short label plus a single close control (and doubles as a
  drag handle). No subtitle sentence.
- Behavior contracts (session-only lifetime, 50-item cap, delivery through the
  shared `paste_method` setting rather than forced direct typing) live as doc
  comments in `pasteboard.rs` and in design notes here.
- Explanatory text in the window is reserved for states that need it (e.g. the empty
  state), and disappears as soon as the user has content.

**Rule of thumb:** if a sentence reads like something a developer writes to explain
the code to another developer, write it as a comment or a note in this file — not in
the UI.
