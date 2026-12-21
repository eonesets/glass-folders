//! Development / test environment hooks (`GF_*` variables).
//!
//! Honoured in unit tests (`cfg(test)`) and in builds with `--features testing` (headless UI scenarios,
//! screenshot/GIF tooling). Normal release builds ignore them, so a stray environment variable cannot
//! switch the shipped app into script/offscreen mode or redirect its desktop folder.

/// Value of an environment variable, or `None` when dev hooks are compiled out.
#[cfg(any(test, feature = "testing"))]
pub fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Value of an environment variable, or `None` when dev hooks are compiled out.
#[cfg(not(any(test, feature = "testing")))]
pub fn env(_name: &str) -> Option<String> {
    None
}

/// Whether an environment variable is set (empty string still counts), or `false` when hooks are compiled out.
#[cfg(any(test, feature = "testing"))]
pub fn flag(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

/// Whether an environment variable is set (empty string still counts), or `false` when hooks are compiled out.
#[cfg(not(any(test, feature = "testing")))]
pub fn flag(_name: &str) -> bool {
    false
}

/// Marker string present in the executable only when built with `--features testing`.
/// `tests/ui/run.ps1` checks for it before launching anything: without the feature `GF_SCRIPT` is ignored
/// and the app would start on the real desktop instead of a throwaway demo one.
#[cfg(feature = "testing")]
pub const TESTING_MARKER: &str = "glass-folders-testing-hooks";

/// Called when script mode starts, so the marker string above ends up in the binary.
#[cfg(feature = "testing")]
pub fn mark_testing_build() {
    std::hint::black_box(TESTING_MARKER);
}

/// Never reached without the feature, because `GF_SCRIPT` is compiled out.
#[cfg(not(feature = "testing"))]
pub fn mark_testing_build() {}
