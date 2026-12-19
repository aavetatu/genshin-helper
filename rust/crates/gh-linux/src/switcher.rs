//! Game <-> browser focus toggle.
//!
//! shortcut: Wayland compositors restrict focus stealing; until a compositor-specific path
//! (e.g. `hyprctl dispatch focuswindow`) lands this reports that no browser was found.

pub struct WindowSwitcher;

impl WindowSwitcher {
    pub fn toggle_game_and_browser(_titles: &[&str], _on_focus_browser_tab: Option<&dyn Fn()>) -> &'static str {
        "no_browser"
    }
    pub fn toggle_game_and_browser_for_provider(
        _titles: &[&str],
        _preferred_provider: Option<&str>,
        _on_focus_browser_tab: Option<&dyn Fn()>,
    ) -> &'static str {
        "no_browser"
    }
}
