//! Handy's own pasteboard: a session-only list of the transcripts Handy
//! produced, separate from the system clipboard and from History.
//!
//! Entries live in memory only (no audio, nothing written to disk) and are
//! gone when Handy quits. The pasteboard shortcut opens a picker window;
//! choosing an entry types that text directly into the app the user was in
//! before the picker opened, so recalling a transcript never overwrites the
//! system clipboard.

use crate::clipboard;
use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use log::{debug, error, warn};
use serde::{Deserialize, Serialize};
use specta::Type;
use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

/// How many recent transcripts the pasteboard keeps for the session.
const MAX_ENTRIES: usize = 50;

const WINDOW_LABEL: &str = "pasteboard";
const WINDOW_WIDTH: f64 = 420.0;
const WINDOW_HEIGHT: f64 = 480.0;
const WINDOW_MIN_WIDTH: f64 = 320.0;
const WINDOW_MIN_HEIGHT: f64 = 220.0;

/// Sent to an already-open picker so it reloads the current entries.
const REFRESH_EVENT: &str = "pasteboard-refresh";

/// Time for the picker to hide and hand focus back to the previous app
/// before the chosen text is typed.
const FOCUS_RETURN_DELAY: Duration = Duration::from_millis(180);
/// Extra beat for the target window to finish becoming foreground.
const FOREGROUND_SETTLE_DELAY: Duration = Duration::from_millis(40);

#[derive(Clone, Debug, Serialize, Deserialize, Type, PartialEq, Eq)]
pub struct PasteboardEntry {
    pub id: u64,
    pub text: String,
    /// Unix epoch seconds, for display only.
    pub timestamp: i64,
}

#[derive(Default)]
struct PasteboardInner {
    entries: VecDeque<PasteboardEntry>,
    next_id: u64,
}

/// Managed app state holding this session's pasteboard entries, newest first.
#[derive(Default)]
pub struct Pasteboard {
    inner: Mutex<PasteboardInner>,
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Pasteboard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add `text` to the pasteboard. Empty text is ignored, and re-recording
    /// the newest transcript just refreshes its timestamp.
    pub fn push(&self, text: &str) -> Option<PasteboardEntry> {
        if text.trim().is_empty() {
            return None;
        }
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(front) = inner.entries.front_mut() {
            if front.text == text {
                front.timestamp = now_epoch_secs();
                return Some(front.clone());
            }
        }
        inner.next_id += 1;
        let entry = PasteboardEntry {
            id: inner.next_id,
            text: text.to_string(),
            timestamp: now_epoch_secs(),
        };
        inner.entries.push_front(entry.clone());
        inner.entries.truncate(MAX_ENTRIES);
        Some(entry)
    }

    /// Every entry, newest first.
    pub fn entries(&self) -> Vec<PasteboardEntry> {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.entries.iter().cloned().collect()
    }

    /// The text of entry `id`, if it is still on the pasteboard.
    pub fn text_for(&self, id: u64) -> Option<String> {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.text.clone())
    }
}

/// Record a finished dictation on Handy's pasteboard.
pub fn record(app: &AppHandle, text: &str) {
    let Some(pasteboard) = app.try_state::<Pasteboard>() else {
        return;
    };
    if let Some(entry) = pasteboard.push(text) {
        debug!(
            "Pasteboard kept transcript {} ({} chars)",
            entry.id,
            entry.text.chars().count()
        );
    }
}

/// Remembers the window that was focused before the picker opened, so focus
/// can be handed back explicitly on platforms where closing our window does
/// not reliably reactivate it.
mod previous_foreground {
    #[cfg(target_os = "windows")]
    mod imp {
        use std::sync::Mutex;
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};

        static PREVIOUS: Mutex<Option<isize>> = Mutex::new(None);

        pub fn remember() {
            // SAFETY: GetForegroundWindow takes no arguments and may return a
            // null/invalid handle, which is handled below.
            let hwnd = unsafe { GetForegroundWindow() };
            let value = if hwnd.is_invalid() {
                None
            } else {
                Some(hwnd.0 as isize)
            };
            *PREVIOUS.lock().unwrap_or_else(|e| e.into_inner()) = value;
        }

        pub fn restore() {
            let previous = PREVIOUS.lock().unwrap_or_else(|e| e.into_inner()).take();
            let Some(value) = previous else {
                return;
            };
            // SAFETY: the handle was a valid foreground window captured in
            // this process; SetForegroundWindow fails harmlessly if it closed.
            unsafe {
                let _ = SetForegroundWindow(windows::Win32::Foundation::HWND(
                    value as *mut core::ffi::c_void,
                ));
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    mod imp {
        // Closing the picker hands focus back to the previous app through the
        // window manager; nothing to capture.
        pub fn remember() {}
        pub fn restore() {}
    }

    pub use imp::{remember, restore};
}

fn hide_pasteboard_on_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        if let Err(e) = window.hide() {
            warn!("Failed to hide the pasteboard window: {e}");
        }
    }
}

/// Hide the picker (Esc, or after a transcript was chosen).
pub fn hide_pasteboard(app: &AppHandle) {
    hide_pasteboard_on_main(app);
}

fn show_pasteboard_on_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        // The shortcut toggles: a second press puts the picker away.
        if window.is_visible().unwrap_or(false) {
            if let Err(e) = window.hide() {
                warn!("Failed to hide the pasteboard window: {e}");
            }
            previous_foreground::restore();
            return;
        }
        previous_foreground::remember();
        if let Err(e) = window.show() {
            warn!("Failed to show the pasteboard window: {e}");
        }
        let _ = window.unminimize();
        let _ = window.set_focus();
        if let Err(e) = window.emit(REFRESH_EVENT, ()) {
            debug!("Could not tell the pasteboard window to refresh: {e}");
        }
        return;
    }

    previous_foreground::remember();
    let mut builder = WebviewWindowBuilder::new(
        app,
        WINDOW_LABEL,
        WebviewUrl::App("src/pasteboard/index.html".into()),
    )
    .title("Handy Pasteboard")
    .inner_size(WINDOW_WIDTH, WINDOW_HEIGHT)
    .min_inner_size(WINDOW_MIN_WIDTH, WINDOW_MIN_HEIGHT)
    .resizable(true)
    .maximizable(false)
    .minimizable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .center()
    .focused(true)
    .visible(true);

    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }

    match builder.build() {
        Ok(window) => {
            let _ = window.set_focus();
            debug!("Pasteboard window created");
        }
        Err(e) => error!("Failed to create the pasteboard window: {e}"),
    }
}

/// Open (or toggle closed) the pasteboard picker.
pub fn show_pasteboard(app: &AppHandle) {
    let app = app.clone();
    if let Err(e) = app.clone().run_on_main_thread(move || {
        show_pasteboard_on_main(&app);
    }) {
        error!("Failed to open the pasteboard on the main thread: {e}");
    }
}

/// Pick a transcript to type into the previously focused app.
///
/// The picker closes first, focus returns to the app the user was in, and the
/// text is then delivered with direct typing so the system clipboard is never
/// read or written.
pub fn paste_from_pasteboard(app: &AppHandle, id: u64) {
    let Some(text) = app
        .try_state::<Pasteboard>()
        .and_then(|pasteboard| pasteboard.text_for(id))
    else {
        warn!("Pasteboard entry {id} is gone");
        return;
    };

    hide_pasteboard_on_main(app);

    let app = app.clone();
    let spawn = std::thread::Builder::new()
        .name("pasteboard-type".into())
        .spawn(move || {
            std::thread::sleep(FOCUS_RETURN_DELAY);
            previous_foreground::restore();
            std::thread::sleep(FOREGROUND_SETTLE_DELAY);

            if crate::utils::foreground_window_is_elevated() {
                notices::raise(
                    &app,
                    Notice::new(NoticeCode::PasteBlockedElevated, NoticeSource::Dictation),
                );
                return;
            }

            if let Err(e) = clipboard::type_text_direct(&text, &app) {
                error!("Failed to type pasteboard transcript: {e}");
                notices::raise(
                    &app,
                    Notice::new(NoticeCode::PasteFailed, NoticeSource::Dictation).with_detail(e),
                );
            } else {
                debug!("Typed pasteboard transcript from the picker");
            }
        });
    if let Err(e) = spawn {
        error!("Failed to start the pasteboard typing thread: {e}");
    }
}

/// Every transcript currently on Handy's pasteboard, newest first.
#[tauri::command]
#[specta::specta]
pub fn pasteboard_list(pasteboard: State<'_, Pasteboard>) -> Vec<PasteboardEntry> {
    pasteboard.entries()
}

/// Type the chosen transcript into the app that was focused before the picker.
#[tauri::command]
#[specta::specta]
pub fn pasteboard_paste(app: AppHandle, id: u64) -> Result<(), String> {
    paste_from_pasteboard(&app, id);
    Ok(())
}

/// Close the pasteboard picker without pasting anything.
#[tauri::command]
#[specta::specta]
pub fn pasteboard_hide(app: AppHandle) -> Result<(), String> {
    hide_pasteboard(&app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_entries_newest_first() {
        let pasteboard = Pasteboard::new();
        let first = pasteboard.push("first").expect("first entry");
        let second = pasteboard.push("second").expect("second entry");

        assert!(second.id > first.id);
        let entries = pasteboard.entries();
        assert_eq!(
            entries.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
            vec!["second", "first"]
        );
        assert_eq!(pasteboard.text_for(first.id).as_deref(), Some("first"));
        assert_eq!(pasteboard.text_for(second.id).as_deref(), Some("second"));
    }

    #[test]
    fn ignores_blank_text() {
        let pasteboard = Pasteboard::new();
        assert!(pasteboard.push("").is_none());
        assert!(pasteboard.push("  \n\t").is_none());
        assert!(pasteboard.entries().is_empty());
    }

    #[test]
    fn repeats_the_newest_transcript_once() {
        let pasteboard = Pasteboard::new();
        let first = pasteboard.push("same").expect("entry");
        let again = pasteboard.push("same").expect("entry");
        assert_eq!(again.id, first.id);
        assert_eq!(pasteboard.entries().len(), 1);
    }

    #[test]
    fn keeps_only_the_most_recent_entries() {
        let pasteboard = Pasteboard::new();
        for index in 0..(MAX_ENTRIES + 5) {
            pasteboard.push(&format!("entry {index}"));
        }
        let entries = pasteboard.entries();
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert_eq!(entries[0].text, format!("entry {}", MAX_ENTRIES + 4));
        assert_eq!(entries[MAX_ENTRIES - 1].text, "entry 5");
    }

    #[test]
    fn unknown_id_has_no_text() {
        let pasteboard = Pasteboard::new();
        assert!(pasteboard.text_for(42).is_none());
    }
}
