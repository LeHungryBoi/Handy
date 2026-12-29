//! Handy's own pasteboard: a session-only list of the transcripts Handy
//! produced, separate from the system clipboard and from History.
//!
//! Entries live in memory only (no audio, nothing written to disk) and are
//! gone when Handy quits. The pasteboard shortcut opens a picker window;
//! choosing an entry delivers that text to the app the user was in before the
//! picker opened through the exact same output path (`clipboard::paste`) as a
//! live dictation, honoring the single configured `paste_method`. On Windows
//! the picker opens next to the text caret (like Win+V), falling back to the
//! mouse cursor or the foreground window, and is shown without activating so
//! the app the user is typing in keeps foreground focus, its IME mode and its
//! input; while visible it captures ↑/↓/Enter/Esc and hides on an outside click
//! or when another window takes foreground focus.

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
// Includes a 10 CSS px transparent margin on each side for the custom card's
// rounded corners and drop shadow (the visible card is 20 px narrower/taller).
const WINDOW_WIDTH: f64 = 440.0;
const WINDOW_HEIGHT: f64 = 500.0;
const WINDOW_MIN_WIDTH: f64 = 340.0;
const WINDOW_MIN_HEIGHT: f64 = 240.0;

/// Sent to an already-open picker so it reloads the current entries.
const REFRESH_EVENT: &str = "pasteboard-refresh";

/// Physical-pixel gap between the caret/cursor and the picker.
const PICKER_GAP_PX: i32 = 8;
/// Height of a virtual anchor rectangle for a point like the mouse cursor, so
/// the picker clears the cursor arrow.
const CURSOR_ANCHOR_HEIGHT_PX: i32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScreenRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl ScreenRect {
    fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    fn contains_point(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    fn intersects(self, other: Self) -> bool {
        self.left < other.right
            && self.right > other.left
            && self.top < other.bottom
            && self.bottom > other.top
    }

    fn center_x(self) -> i32 {
        self.left + self.width() / 2
    }

    fn center_y(self) -> i32 {
        self.top + self.height() / 2
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerAnchor {
    Caret(ScreenRect),
    Cursor { x: i32, y: i32 },
    Window(ScreenRect),
}

impl PickerAnchor {
    fn rect(self) -> ScreenRect {
        match self {
            Self::Caret(rect) | Self::Window(rect) => rect,
            Self::Cursor { x, y } => ScreenRect {
                left: x,
                top: y,
                right: x,
                bottom: y + CURSOR_ANCHOR_HEIGHT_PX,
            },
        }
    }
}

/// Chooses physical screen coordinates `(x, y)` for the picker inside
/// `work_area` (which already excludes the taskbar). For caret/cursor anchors it
/// opens just below the anchor and flips above when space below runs out, like
/// Win+V. Window anchors center the picker over the window.
fn picker_position(
    anchor: PickerAnchor,
    work_area: ScreenRect,
    popup_width: i32,
    popup_height: i32,
) -> (i32, i32) {
    let max_x = (work_area.right - popup_width).max(work_area.left);
    let max_y = (work_area.bottom - popup_height).max(work_area.top);

    if let PickerAnchor::Window(window_rect) = anchor {
        let x = (window_rect.center_x() - popup_width / 2).clamp(work_area.left, max_x);
        let y = (window_rect.center_y() - popup_height / 2).clamp(work_area.top, max_y);
        return (x, y);
    }

    let rect = anchor.rect();
    let below_y = rect.bottom + PICKER_GAP_PX;
    let above_y = rect.top - PICKER_GAP_PX - popup_height;
    let preferred_y = if below_y <= max_y {
        below_y
    } else if above_y >= work_area.top {
        above_y
    } else if (work_area.bottom - rect.bottom) >= (rect.top - work_area.top) {
        below_y
    } else {
        above_y
    };
    let y = preferred_y.clamp(work_area.top, max_y);
    let x = rect.left.clamp(work_area.left, max_x);
    (x, y)
}

#[cfg(target_os = "windows")]
fn position_pasteboard_on_windows(window: &tauri::WebviewWindow) -> Result<(), String> {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        ClientToScreen, GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowRect, SetWindowPos,
        GUITHREADINFO, SWP_NOACTIVATE, SWP_NOZORDER,
    };

    const MAX_CARET_WIDTH_PX: i32 = 64;
    const MAX_CARET_HEIGHT_PX: i32 = 200;

    fn to_rect(rect: ScreenRect) -> RECT {
        RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }

    fn from_rect(rect: RECT) -> ScreenRect {
        ScreenRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }

    fn window_rect(hwnd: windows::Win32::Foundation::HWND) -> Option<ScreenRect> {
        let mut rect = RECT::default();
        // SAFETY: hwnd is checked by the caller and rect outlives the call.
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
            let rect = from_rect(rect);
            if rect.width() > 0 && rect.height() > 0 {
                return Some(rect);
            }
        }
        None
    }

    let hwnd = window
        .hwnd()
        .map_err(|error| format!("failed to get pasteboard window handle: {error}"))?;
    let mut outer = RECT::default();
    // SAFETY: hwnd belongs to the picker window and outer outlives the call.
    unsafe { GetWindowRect(hwnd, &mut outer) }
        .map_err(|error| format!("failed to read pasteboard window bounds: {error}"))?;
    let outer = from_rect(outer);

    // Resolve the anchor before showing the picker so the foreground thread
    // still belongs to the app the user is typing in.
    let foreground = unsafe { GetForegroundWindow() };
    let foreground_rect = if foreground.is_invalid() {
        None
    } else {
        window_rect(foreground)
    };

    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let got_gui = unsafe { GetGUIThreadInfo(0, &mut gui) }.is_ok();

    let mut anchor = foreground_rect
        .map(PickerAnchor::Window)
        .unwrap_or(PickerAnchor::Window(ScreenRect {
            left: outer.left,
            top: outer.top,
            right: outer.right,
            bottom: outer.bottom,
        }));

    let mut found_caret = false;
    if got_gui && !gui.hwndCaret.is_invalid() {
        let rc = gui.rcCaret;
        let caret_w = rc.right - rc.left;
        let caret_h = rc.bottom - rc.top;
        let mut top_left = POINT {
            x: rc.left,
            y: rc.top,
        };
        let mut bottom_right = POINT {
            x: rc.right,
            y: rc.bottom,
        };
        let plausible_size = (0..=MAX_CARET_WIDTH_PX).contains(&caret_w)
            && (6..=MAX_CARET_HEIGHT_PX).contains(&caret_h);
        // SAFETY: hwndCaret came from the foreground thread's GUI info; both
        // points outlive the calls.
        let converted = plausible_size
            && unsafe { ClientToScreen(gui.hwndCaret, &mut top_left) }.as_bool()
            && unsafe { ClientToScreen(gui.hwndCaret, &mut bottom_right) }.as_bool();
        if converted {
            let screen_caret = ScreenRect {
                left: top_left.x,
                top: top_left.y,
                right: bottom_right.x,
                bottom: bottom_right.y,
            };
            // Reject stale or off-screen carets outside the foreground window.
            let in_foreground = foreground_rect
                .map(|rect| screen_caret.intersects(rect))
                .unwrap_or(true);
            if in_foreground {
                anchor = PickerAnchor::Caret(screen_caret);
                found_caret = true;
            }
        }
    }

    if !found_caret {
        let mut cursor = POINT::default();
        // SAFETY: cursor outlives the call.
        if unsafe { GetCursorPos(&mut cursor) }.is_ok()
            && foreground_rect
                .map(|rect| rect.contains_point(cursor.x, cursor.y))
                .unwrap_or(true)
        {
            anchor = PickerAnchor::Cursor {
                x: cursor.x,
                y: cursor.y,
            };
        }
    }

    let anchor_win_rect = to_rect(anchor.rect());
    // SAFETY: anchor_win_rect outlives the call.
    let monitor = unsafe { MonitorFromRect(&anchor_win_rect, MONITOR_DEFAULTTONEAREST) };
    let mut monitor_info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: monitor came from MonitorFromRect and monitor_info outlives the call.
    if !unsafe { GetMonitorInfoW(monitor, &mut monitor_info) }.as_bool() {
        return Err("failed to read monitor work area".to_string());
    }
    let work_area = from_rect(monitor_info.rcWork);
    let popup_w = outer.width().min(work_area.width().max(1));
    let popup_h = outer.height().min(work_area.height().max(1));
    let (x, y) = picker_position(anchor, work_area, popup_w, popup_h);

    // SAFETY: hwnd is valid; SetWindowPos moves/resizes without stealing focus
    // or changing z-order before the picker is shown.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            popup_w,
            popup_h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
    }
    .map_err(|error| format!("failed to position pasteboard window: {error}"))?;

    debug!("Pasteboard positioned near {anchor:?} at ({x}, {y}) size {popup_w}x{popup_h}");
    Ok(())
}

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

/// Keyboard/pointer handling for the non-activating Windows picker.
///
/// A focused picker window moves the user's IME context away from the app they
/// are typing in, and on Windows 11 Microsoft Pinyin resets that app's
/// Chinese/English mode when focus returns (tao's `set_focus` fallback also
/// injects an Alt tap, which while Shift is held forms the Alt+Shift
/// input-language hotkey). The picker is therefore created with
/// `WS_EX_NOACTIVATE` and never takes focus. While it is visible, a small
/// helper thread grabs just ↑/↓/Enter/Esc with `RegisterHotKey`, forwards them
/// to the picker UI as `pasteboard-key` events, and hides the picker when the
/// user clicks outside it or another window takes the foreground.
#[cfg(target_os = "windows")]
mod picker_capture {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};

    use log::warn;
    use tauri::{AppHandle, Emitter};
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, GetWindowRect, IsWindowVisible,
        MsgWaitForMultipleObjects, PeekMessageW, MSG, PM_REMOVE, QS_ALLINPUT, WM_HOTKEY,
    };

    use super::{hide_pasteboard_on_main, WINDOW_LABEL};

    /// Event the picker UI listens for; payload is a DOM-style key name.
    const KEY_EVENT: &str = "pasteboard-key";

    const ID_ARROW_UP: i32 = 0x484B_0001;
    const ID_ARROW_DOWN: i32 = 0x484B_0002;
    const ID_ENTER: i32 = 0x484B_0003;
    const ID_ESCAPE: i32 = 0x484B_0004;

    const HOTKEYS: [(i32, u32, &str); 4] = [
        (ID_ARROW_UP, 0x26, "ArrowUp"),
        (ID_ARROW_DOWN, 0x28, "ArrowDown"),
        (ID_ENTER, 0x0D, "Enter"),
        (ID_ESCAPE, 0x1B, "Escape"),
    ];

    struct Session {
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    static SESSION: Mutex<Option<Session>> = Mutex::new(None);

    /// Start capturing picker keys. Replaces any previous session.
    pub(super) fn start(app: &AppHandle, picker: HWND) {
        stop();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let app = app.clone();
        let picker = picker.0 as isize;
        // The app the user is typing in. Showing the picker non-activating
        // leaves it foreground; switching to anything else hides the picker.
        let foreground = unsafe { GetForegroundWindow() };
        let owner = if foreground.0 as isize == picker {
            0
        } else {
            foreground.0 as isize
        };
        match thread::Builder::new()
            .name("pasteboard-capture".into())
            .spawn(move || run(app, picker, owner, thread_stop))
        {
            Ok(handle) => {
                let mut slot = SESSION.lock().unwrap_or_else(|e| e.into_inner());
                *slot = Some(Session {
                    stop,
                    handle: Some(handle),
                });
            }
            Err(e) => warn!("Failed to start pasteboard capture: {e}"),
        }
    }

    /// Stop the capture helper (called whenever the picker hides).
    pub(super) fn stop() {
        let session = {
            let mut slot = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            slot.take()
        };
        if let Some(mut session) = session {
            session.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = session.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn hide_soon(app: &AppHandle) {
        let app = app.clone();
        let _ = app
            .clone()
            .run_on_main_thread(move || hide_pasteboard_on_main(&app));
    }

    fn run(app: AppHandle, picker: isize, owner: isize, stop: Arc<AtomicBool>) {
        let mut registered = Vec::new();
        for (id, vk, _) in HOTKEYS {
            // SAFETY: registering a hotkey on this thread's message queue.
            if unsafe { RegisterHotKey(None, id, HOT_KEY_MODIFIERS(0), vk) }.is_ok() {
                registered.push(id);
            } else {
                warn!("Failed to register pasteboard key {vk:#x}");
            }
        }
        let picker_hwnd = HWND(picker as *mut core::ffi::c_void);
        let mut msg = MSG::default();
        let mut prev_lbutton = false;
        while !stop.load(Ordering::SeqCst) {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_HOTKEY {
                        let id = msg.wParam.0 as i32;
                        if let Some((_, _, key)) = HOTKEYS.iter().find(|(h, _, _)| *h == id) {
                            if let Err(e) = app.emit_to(WINDOW_LABEL, KEY_EVENT, *key) {
                                warn!("Failed to forward pasteboard key: {e}");
                            }
                        }
                    }
                }
                if !IsWindowVisible(picker_hwnd).as_bool() {
                    break;
                }
                let foreground = GetForegroundWindow();
                if foreground != picker_hwnd && owner != 0 && foreground.0 as isize != owner {
                    hide_soon(&app);
                    break;
                }
                let down = (GetAsyncKeyState(0x01) as u16 & 0x8000) != 0;
                if down && !prev_lbutton {
                    let mut pt = POINT::default();
                    let mut rect = RECT::default();
                    let inside = GetCursorPos(&mut pt).is_ok()
                        && GetWindowRect(picker_hwnd, &mut rect).is_ok()
                        && pt.x >= rect.left
                        && pt.x < rect.right
                        && pt.y >= rect.top
                        && pt.y < rect.bottom;
                    if !inside {
                        hide_soon(&app);
                        break;
                    }
                }
                prev_lbutton = down;
                let _ = MsgWaitForMultipleObjects(None, false, 10, QS_ALLINPUT);
            }
        }
        for id in registered {
            // SAFETY: unregistering hotkeys registered on this thread.
            unsafe {
                let _ = UnregisterHotKey(None, id);
            }
        }
    }
}

fn hide_pasteboard_on_main(app: &AppHandle) {
    #[cfg(target_os = "windows")]
    picker_capture::stop();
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

fn position_before_show(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    if let Err(e) = position_pasteboard_on_windows(window) {
        warn!("Failed to position pasteboard near the caret ({e}); centering instead");
        let _ = window.center();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window.center();
    }
}

/// Reveals the picker. On Windows it is shown non-activating (the window is
/// created with `WS_EX_NOACTIVATE`) so the user's app keeps foreground focus,
/// its IME language/mode and its input without any focus hand-off; other
/// platforms give the picker focus as before.
fn reveal_pasteboard_window(app: &AppHandle, window: &tauri::WebviewWindow) {
    if let Err(e) = window.show() {
        warn!("Failed to show the pasteboard window: {e}");
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = window.hwnd() {
            picker_capture::start(app, hwnd);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn show_pasteboard_on_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        // The shortcut toggles: a second press puts the picker away.
        if window.is_visible().unwrap_or(false) {
            hide_pasteboard_on_main(app);
            previous_foreground::restore();
            return;
        }
        previous_foreground::remember();
        position_before_show(&window);
        reveal_pasteboard_window(app, &window);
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
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .visible(false);

    #[cfg(target_os = "windows")]
    {
        // `WS_EX_NOACTIVATE`: showing or clicking the picker must never take
        // focus from the app the user is typing in. A focused picker made
        // Windows 11 Microsoft Pinyin reset that app's Chinese/English mode on
        // every Shift+V.
        builder = builder.focusable(false);
    }
    #[cfg(not(target_os = "windows"))]
    {
        builder = builder.center();
    }

    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }

    match builder.build() {
        Ok(window) => {
            position_before_show(&window);
            reveal_pasteboard_window(app, &window);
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

/// Deliver a chosen transcript to the previously focused app.
///
/// The picker closes first and focus returns to the app the user was in. The
/// text then goes through `clipboard::paste`, the exact same output entry point
/// as a live dictation, so it obeys the configured `paste_method` (Stealth by
/// default, not forced direct typing).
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
        .name("pasteboard-paste".into())
        .spawn(move || {
            std::thread::sleep(FOCUS_RETURN_DELAY);
            previous_foreground::restore();
            std::thread::sleep(FOREGROUND_SETTLE_DELAY);

            match clipboard::paste(text, app.clone()) {
                Ok(clipboard::PasteOutcome::Pasted) => {
                    debug!("Delivered pasteboard transcript via configured paste method");
                }
                Ok(clipboard::PasteOutcome::Blocked) => {
                    notices::raise(
                        &app,
                        Notice::new(NoticeCode::PasteBlockedElevated, NoticeSource::Dictation),
                    );
                }
                Err(e) => {
                    error!("Failed to paste pasteboard transcript: {e}");
                    notices::raise(
                        &app,
                        Notice::new(NoticeCode::PasteFailed, NoticeSource::Dictation)
                            .with_detail(e),
                    );
                }
            }
        });
    if let Err(e) = spawn {
        error!("Failed to start the pasteboard paste thread: {e}");
    }
}

/// Every transcript currently on Handy's pasteboard, newest first.
#[tauri::command]
#[specta::specta]
pub fn pasteboard_list(pasteboard: State<'_, Pasteboard>) -> Vec<PasteboardEntry> {
    pasteboard.entries()
}

/// Deliver the chosen transcript into the app that was focused before the picker.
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

    fn assert_fits_in_work_area(pos: (i32, i32), popup_w: i32, popup_h: i32, work: ScreenRect) {
        let (x, y) = pos;
        assert!(
            x >= work.left && x + popup_w <= work.right,
            "horizontal overflow: pos={pos:?} w={popup_w} work={work:?}"
        );
        assert!(
            y >= work.top && y + popup_h <= work.bottom,
            "vertical overflow: pos={pos:?} h={popup_h} work={work:?}"
        );
    }

    #[test]
    fn places_picker_below_caret_when_space_allows() {
        let work = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let caret = ScreenRect {
            left: 500,
            top: 200,
            right: 502,
            bottom: 220,
        };
        let pos = picker_position(PickerAnchor::Caret(caret), work, 420, 480);
        assert_eq!(pos, (500, 228));
        assert_fits_in_work_area(pos, 420, 480, work);
    }

    #[test]
    fn flips_above_caret_near_bottom_or_taskbar() {
        let work = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let caret = ScreenRect {
            left: 300,
            top: 1010,
            right: 302,
            bottom: 1035,
        };
        let pos = picker_position(PickerAnchor::Caret(caret), work, 420, 480);
        assert_eq!(pos, (300, 1010 - PICKER_GAP_PX - 480));
        assert_fits_in_work_area(pos, 420, 480, work);
    }

    #[test]
    fn right_edge_caret_never_pushes_picker_off_screen() {
        let work = ScreenRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        // Caret flush against the right edge, and even a bogus caret past it.
        for caret_left in [1500, 1800, 1918, 1920, 2500] {
            let caret = ScreenRect {
                left: caret_left,
                top: 300,
                right: caret_left + 2,
                bottom: 320,
            };
            let pos = picker_position(PickerAnchor::Caret(caret), work, 420, 480);
            assert!(pos.0 <= work.right - 420);
            assert_fits_in_work_area(pos, 420, 480, work);
        }
    }

    #[test]
    fn all_screen_edges_and_secondary_monitors_stay_inside_work_area() {
        // Covers primary work area (taskbar bottom) and a secondary monitor to
        // the left/above the primary (negative coordinates, taskbar on the left).
        let work_areas = [
            ScreenRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            ScreenRect {
                left: -1880,
                top: -200,
                right: 0,
                bottom: 880,
            },
        ];
        for work in work_areas {
            let xs = [
                work.left - 50,
                work.left,
                work.left + 1,
                work.right - 2,
                work.right,
                work.right + 50,
            ];
            let ys = [
                work.top - 50,
                work.top,
                work.top + 1,
                work.bottom - 2,
                work.bottom,
                work.bottom + 50,
            ];
            for x in xs {
                for y in ys {
                    let caret = ScreenRect {
                        left: x,
                        top: y,
                        right: x + 2,
                        bottom: y + 20,
                    };
                    for anchor in [
                        PickerAnchor::Caret(caret),
                        PickerAnchor::Cursor { x, y },
                        PickerAnchor::Window(ScreenRect {
                            left: x - 300,
                            top: y - 200,
                            right: x + 300,
                            bottom: y + 200,
                        }),
                    ] {
                        let pos = picker_position(anchor, work, 420, 480);
                        assert_fits_in_work_area(pos, 420, 480, work);
                    }
                }
            }

            // Even if the window is larger than the monitor work area, position
            // clamps to the work area's top-left instead of panicking.
            let tiny_pos = picker_position(
                PickerAnchor::Caret(ScreenRect {
                    left: work.right - 2,
                    top: work.bottom - 20,
                    right: work.right,
                    bottom: work.bottom,
                }),
                work,
                4000,
                3000,
            );
            assert_eq!(tiny_pos, (work.left, work.top));
        }
    }
}
