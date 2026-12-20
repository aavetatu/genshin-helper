//! Hyprland IPC: list and focus windows (Wayland and XWayland alike) through the compositor's
//! request socket. Window handles here are Hyprland window addresses.
//!
//! shortcut: Hyprland only; other compositors report no browser window until they get an
//! equivalent (e.g. wlr-foreign-toplevel-management).

use gh_core::browser_titles::{BROWSER_KEYWORDS, provider_browser_keywords};
use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// Substrings of the window classes of browsers that can host the map.
const BROWSER_CLASSES: [&str; 13] = [
    "firefox", "zen", "chrom", "brave", "vivaldi", "edge", "librewolf", "floorp", "waterfox",
    "opera", "thorium", "mullvad", "tor-browser",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Client {
    pub address: isize,
    pub class: String,
    pub title: String,
    pub xwayland: bool,
    /// 0 = focused most recently.
    pub focus_order: i64,
}

fn socket_path() -> Option<PathBuf> {
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join("hypr").join(sig).join(".socket.sock"))
}

fn request(command: &str) -> Option<String> {
    let mut stream = UnixStream::connect(socket_path()?).ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    stream.set_write_timeout(Some(Duration::from_millis(500))).ok()?;
    stream.write_all(command.as_bytes()).ok()?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).ok()?;
    Some(reply)
}

fn parse_client(v: &Value) -> Option<Client> {
    let hex = v.get("address")?.as_str()?.strip_prefix("0x")?;
    let visible = v.get("mapped").and_then(Value::as_bool).unwrap_or(true)
        && !v.get("hidden").and_then(Value::as_bool).unwrap_or(false);
    visible.then_some(())?;
    Some(Client {
        address: isize::from_str_radix(hex, 16).ok()?,
        class: v.get("class")?.as_str()?.to_owned(),
        title: v.get("title")?.as_str()?.to_owned(),
        xwayland: v.get("xwayland").and_then(Value::as_bool).unwrap_or(false),
        focus_order: v.get("focusHistoryID").and_then(Value::as_i64).unwrap_or(i64::MAX),
    })
}

pub(crate) fn clients() -> Vec<Client> {
    request("j/clients")
        .and_then(|r| serde_json::from_str::<Value>(&r).ok())
        .and_then(|v| v.as_array().map(|a| a.iter().filter_map(parse_client).collect()))
        .unwrap_or_default()
}

pub(crate) fn active() -> Option<Client> {
    serde_json::from_str::<Value>(&request("j/activewindow")?).ok().as_ref().and_then(parse_client)
}

/// Space reserved by bars on monitor `name` as `[left, top, right, bottom]`; `None` outside Hyprland.
pub(crate) fn reserved(name: &str) -> Option<[i32; 4]> {
    let monitors: Value = serde_json::from_str(&request("j/monitors")?).ok()?;
    let m = monitors.as_array()?.iter().find(|m| m.get("name").and_then(Value::as_str) == Some(name))?;
    let r: Vec<i32> = m.get("reserved")?.as_array()?.iter().filter_map(|v| v.as_i64()?.try_into().ok()).collect();
    r.try_into().ok()
}

/// Focuses a window: Hyprland 0.57+ Lua dispatch first, then the older `focuswindow` syntax.
pub(crate) fn focus(address: isize) -> bool {
    let ok = |cmd: String| request(&cmd).is_some_and(|r| r.trim() == "ok");
    ok(format!("dispatch hl.dsp.focus({{ window = \"address:0x{address:x}\" }})"))
        || ok(format!("dispatch focuswindow address:0x{address:x}"))
}

/// Whether Hyprland's focused window is an XWayland window titled `title`; `None` outside
/// Hyprland. XWayland keeps `_NET_ACTIVE_WINDOW` on the game after a switch to another
/// workspace, so X11 alone cannot tell that the game lost focus.
pub(crate) fn xwayland_window_focused(title: &str) -> Option<bool> {
    let reply = request("j/activewindow")?;
    let active = serde_json::from_str::<Value>(&reply).ok();
    Some(active.as_ref().and_then(parse_client).is_some_and(|c| c.xwayland && c.title == title))
}

/// How well `client` matches as the map browser: 3 active provider's map tab, 2 any map tab,
/// 1 any browser (only when `specific_only` is false). Same tiers as the Windows finder.
pub(crate) fn browser_rank(client: &Client, preferred_provider: Option<&str>, specific_only: bool) -> Option<u8> {
    let class = client.class.to_ascii_lowercase();
    if !BROWSER_CLASSES.iter().any(|b| class.contains(b)) {
        return None;
    }
    let title = client.title.to_lowercase();
    if preferred_provider.is_some_and(|p| provider_browser_keywords(p).iter().any(|kw| title.contains(kw))) {
        Some(3)
    } else if BROWSER_KEYWORDS.iter().any(|kw| title.contains(kw)) {
        Some(2)
    } else {
        (!specific_only).then_some(1)
    }
}

/// Best map browser window: highest rank, then most recently focused.
pub(crate) fn find_browser(preferred_provider: Option<&str>, specific_only: bool) -> Option<isize> {
    clients()
        .into_iter()
        .filter_map(|c| Some((browser_rank(&c, preferred_provider, specific_only)?, -c.focus_order, c.address)))
        .max()
        .map(|(_, _, address)| address)
}

/// The game's window among Hyprland clients (an XWayland window with an exact game title).
pub(crate) fn find_game(titles: &[&str]) -> Option<isize> {
    clients()
        .into_iter()
        .find(|c| c.xwayland && crate::x11::title_matches(&c.title, titles))
        .map(|c| c.address)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(class: &str, title: &str) -> Client {
        Client { address: 1, class: class.into(), title: title.into(), xwayland: false, focus_order: 0 }
    }

    #[test]
    fn ranks_map_tabs_over_plain_browsers_and_ignores_other_apps() {
        let map = client("firefox", "Teyvat Interactive Map - HoYoLAB — Mozilla Firefox");
        let news = client("zen", "Some news site — Zen Browser");
        let chat = client("equibop", "Discord | HoYoLAB interactive map talk");
        let appsample = client("chromium", "Genshin Impact Interactive World Map - AppSample");
        assert_eq!(browser_rank(&map, Some("hoyolab"), true), Some(3));
        assert_eq!(browser_rank(&map, Some("kongying"), true), Some(2));
        assert_eq!(browser_rank(&appsample, Some("appsample"), true), Some(3));
        assert_eq!(browser_rank(&news, Some("hoyolab"), true), None);
        assert_eq!(browser_rank(&news, Some("hoyolab"), false), Some(1));
        assert_eq!(browser_rank(&chat, Some("hoyolab"), false), None, "not a browser");
    }

    #[test]
    fn parses_hyprland_client_json_and_skips_hidden_windows() {
        let v: Value = serde_json::from_str(
            r#"[{"address":"0x560affcc0070","class":"firefox","title":"Map","xwayland":false,"mapped":true,"hidden":false,"focusHistoryID":6},
                {"address":"0x560b006f81d0","class":"steam_app_0","title":"Genshin Impact","xwayland":true,"mapped":true,"hidden":true,"focusHistoryID":1}]"#,
        )
        .unwrap();
        let parsed: Vec<_> = v.as_array().unwrap().iter().filter_map(parse_client).collect();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].address, 0x560a_ffcc_0070);
        assert_eq!(parsed[0].focus_order, 6);
    }

    /// Read-only, needs Hyprland: `cargo test -p gh-linux live_hyprland -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_hyprland_lists_windows() {
        let all = clients();
        assert!(!all.is_empty(), "no Hyprland clients (not running under Hyprland?)");
        for c in &all {
            println!("{:#x} {:12} xwayland={} rank={:?}", c.address, c.class, c.xwayland, browser_rank(c, Some("hoyolab"), false));
        }
        println!("active: {:?}", active().map(|c| c.class));
        println!("map browser: {:?}, game: {:?}", find_browser(Some("hoyolab"), false), find_game(&["Genshin Impact", "原神"]));
        // Re-focusing the focused window changes nothing but proves the dispatch syntax works.
        if let Some(a) = active() {
            assert!(focus(a.address), "focus dispatch rejected by this Hyprland version");
            assert_eq!(xwayland_window_focused(&a.title), Some(a.xwayland));
        }
    }
}
