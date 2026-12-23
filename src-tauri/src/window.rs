//! Remembers the size of the window. Not its position, so it cannot open on a
//! screen that is no longer there.

use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::{LogicalSize, WebviewWindow, Window};

use crate::settings;

/// Not part of the settings, because the UI replaces those as a whole.
const FILE_NAME: &str = "window.json";

/// Without the scaling of the screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    size: Option<(f64, f64)>,
    maximized: bool,
}

/// Shows the window, which starts hidden so that it does not jump.
pub fn restore(window: &WebviewWindow, folder: &Path) -> tauri::Result<()> {
    // The usual size is better than no window.
    let _ = resize(window, folder);
    window.show()
}

fn resize(window: &WebviewWindow, folder: &Path) -> tauri::Result<()> {
    let saved: Saved = settings::load_json(folder, FILE_NAME);
    if let (Some(size), Some(monitor)) = (saved.size, window.current_monitor()?) {
        let screen = monitor
            .work_area()
            .size
            .to_logical::<f64>(monitor.scale_factor());
        let (width, height) = fit(size, (screen.width, screen.height));
        window.set_size(LogicalSize::new(width, height))?;
        window.center()?;
    }
    if saved.maximized {
        window.maximize()?;
    }
    Ok(())
}

/// Smaller than the screen. The window itself takes care of its smallest size.
fn fit(size: (f64, f64), screen: (f64, f64)) -> (f64, f64) {
    (size.0.clamp(0.0, screen.0), size.1.clamp(0.0, screen.1))
}

/// Called when the window closes. A size that cannot be saved is not worth an error.
pub fn remember(window: &Window) {
    let _ = try_remember(window);
}

fn try_remember(window: &Window) -> Result<(), Box<dyn std::error::Error>> {
    if window.is_minimized()? {
        return Ok(());
    }
    let folder = settings::folder(window)?;
    let mut saved: Saved = settings::load_json(&folder, FILE_NAME);
    saved.maximized = window.is_maximized()?;
    // The size to go back to later is the one before maximizing.
    if !saved.maximized {
        let size = window.inner_size()?.to_logical(window.scale_factor()?);
        saved.size = Some((size.width, size.height));
    }
    Ok(settings::save_json(&folder, FILE_NAME, &saved)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_size_never_exceeds_the_screen() {
        let screen = (1280.0, 680.0);
        assert_eq!(fit((1000.0, 600.0), screen), (1000.0, 600.0));
        assert_eq!(fit((2500.0, 1400.0), screen), screen);
        assert_eq!(fit((-5.0, 600.0), screen), (0.0, 600.0));
    }

    #[test]
    fn the_size_survives_a_restart_and_a_damaged_file_does_not_matter() {
        let dir = tempfile::TempDir::new().unwrap();
        let load = || settings::load_json::<Saved>(dir.path(), FILE_NAME);
        assert_eq!(load(), Saved::default());
        let saved = Saved {
            size: Some((900.0, 650.5)),
            maximized: true,
        };
        settings::save_json(dir.path(), FILE_NAME, &saved).unwrap();
        assert_eq!(load(), saved);
        std::fs::write(dir.path().join(FILE_NAME), "{ not json").unwrap();
        assert_eq!(load(), Saved::default());
    }
}
