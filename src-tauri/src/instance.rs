//! Keeps the app to one window. Starting it again brings that window forward.

use std::ptr::null;

use tauri::{AppHandle, Manager};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows_sys::w;

/// An event that later starts of the app use to call the first one.
pub struct FirstInstance(HANDLE);

// SAFETY: a handle belongs to the process, not to the thread that opened it.
unsafe impl Send for FirstInstance {}

impl FirstInstance {
    /// Returns `None` if the app is already running, after calling its window.
    pub fn claim() -> Option<Self> {
        // SAFETY: the name is a valid string, and the handle is only used here
        // or closed.
        unsafe {
            let event = CreateEventW(null(), 0, 0, w!("Local\\io.github.batu-alp.reclaim"));
            if !event.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                // Windows only lets the program the user just started pass on
                // the right to come to the front.
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(event);
                CloseHandle(event);
                return None;
            }
            // Without an event the app still works, just not as one window.
            Some(Self(event))
        }
    }

    /// Shows the window whenever the app is started again.
    pub fn listen(self, app: AppHandle) {
        if self.0.is_null() {
            return;
        }
        std::thread::spawn(move || {
            let event = self;
            // SAFETY: the handle stays open as long as the app runs.
            while unsafe { WaitForSingleObject(event.0, INFINITE) } == WAIT_OBJECT_0 {
                let Some(window) = app.get_webview_window("main") else {
                    continue;
                };
                if let Ok(window) = window.hwnd() {
                    bring_forward(window.0);
                }
            }
        });
    }
}

/// Tauri's `set_focus` does nothing for a window that was just minimized.
fn bring_forward(window: HANDLE) {
    // SAFETY: these calls ignore a window that no longer exists.
    unsafe {
        // Restoring a window that is not minimized would shrink a maximized one.
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
}
