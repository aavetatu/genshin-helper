//! Game <-> browser focus toggle (Quick-Switch `Alt+Q`) through Hyprland IPC.
//!
//! Same steps and return values as `gh-win32::switcher::toggle_with_ops_for_provider`:
//! from the game, ask the extension to bring the map tab forward, wait briefly for a map-titled
//! browser window, else any browser; from elsewhere, focus the game. Outside Hyprland no window
//! can be listed, so it reports "no_browser" as before.

use crate::hyprland;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

const FOCUS_TAB_POLL_TIMEOUT: Duration = Duration::from_millis(150);
const FOCUS_TAB_POLL_INTERVAL: Duration = Duration::from_millis(15);

pub struct WindowSwitcher;

impl WindowSwitcher {
    pub fn toggle_game_and_browser(titles: &[&str], on_focus_browser_tab: Option<&dyn Fn()>) -> &'static str {
        Self::toggle_game_and_browser_for_provider(titles, None, on_focus_browser_tab)
    }

    pub fn toggle_game_and_browser_for_provider(
        titles: &[&str],
        preferred_provider: Option<&str>,
        on_focus_browser_tab: Option<&dyn Fn()>,
    ) -> &'static str {
        let game = hyprland::find_game(titles);
        let foreground = hyprland::active().map(|c| c.address);

        if game.is_some() && foreground == game {
            let mut browser = None;
            if let Some(cb) = on_focus_browser_tab {
                let _ = catch_unwind(AssertUnwindSafe(cb));
                let deadline = Instant::now() + FOCUS_TAB_POLL_TIMEOUT;
                while browser.is_none() && Instant::now() < deadline {
                    browser = hyprland::find_browser(preferred_provider, true);
                    if browser.is_none() {
                        std::thread::sleep(FOCUS_TAB_POLL_INTERVAL);
                    }
                }
            }
            return match browser.or_else(|| hyprland::find_browser(preferred_provider, false)) {
                Some(b) => {
                    hyprland::focus(b);
                    "browser"
                }
                None => "no_browser",
            };
        }
        if let Some(g) = game {
            hyprland::focus(g);
            return "game";
        }
        match hyprland::find_browser(preferred_provider, false) {
            Some(b) => {
                hyprland::focus(b);
                "browser"
            }
            None => "none",
        }
    }
}
