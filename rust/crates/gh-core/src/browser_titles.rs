//! Browser window titles that identify interactive map tabs, shared by the Windows and Linux
//! window finders (Quick-Switch `Alt+Q`, map-browser foreground checks).

pub const BROWSER_KEYWORDS: [&str; 11] = [
    "hoyolab",
    "interactive map",
    "interactive world map",
    "bản đồ tương tác",
    "テイワットマップ",
    "genshin helper",
    "appsample",
    "yuanshen",
    "原神地图",
    "mapgenie",
    "gamedot",
];

/// Title keywords specific to an individual interactive map provider (used so Quick-Switch
/// `Alt+Q` focuses the exact browser window hosting the active map provider when multiple
/// browsers with different map sources are open simultaneously).
pub fn provider_browser_keywords(provider: &str) -> &'static [&'static str] {
    match provider.trim().to_ascii_lowercase().as_str() {
        "hoyolab" | "miyoushe" => &[
            "hoyolab",
            "bản đồ tương tác",
            "teyvat interactive map",
            "テイワットマップ",
            "interactive map",
        ],
        "appsample" => &["appsample", "genshin impact interactive world map"],
        "kongying" => &["yuanshen", "原神地图", "空荧"],
        "mapgenie" => &["mapgenie"],
        "gamedot" => &["gamedot"],
        _ => &[],
    }
}
