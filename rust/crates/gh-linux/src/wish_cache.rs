//! Wish-history cache discovery: the Windows module, with the running game found through
//! `/proc/<pid>/maps` (see the `cfg(not(windows))` parts there).

#[path = "../../gh-win32/src/wish_cache.rs"]
mod shared;

pub use shared::*;

#[cfg(test)]
mod live_tests {
    /// Run with the game open: `cargo test -p gh-linux live_probe -- --ignored --nocapture`.
    /// Prints only counts and paths, never the URL.
    #[test]
    #[ignore = "needs the game running under Wine"]
    fn live_probe_finds_running_game_cache() {
        let probe = super::probe_wish_cache(None);
        let files: Vec<_> = probe.cache_files.iter().map(|f| f.path.clone()).collect();
        println!("game={} cache={} files={files:?}", probe.game_found, probe.cache_found);
        assert!(probe.game_found && probe.cache_found && !files.is_empty());
    }
}
