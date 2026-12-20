//! The version of this build, as users see it (About, `opendtf --version`).
//!
//! Release builds are stamped by the release workflow from the git tag
//! (`OPENDTF_BUILD_VERSION`, e.g. `v1.0.0-rc.9`) and commit
//! (`OPENDTF_BUILD_COMMIT`), so a release candidate shows as such even though
//! it is built from the `1.0.0` crate version. Other builds show the crate
//! version marked `(dev)`.

/// The crate (workspace) version, e.g. `1.0.0`.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The release this build came from, without the `v`, if stamped.
pub fn release() -> Option<&'static str> {
    option_env!("OPENDTF_BUILD_VERSION")
        .map(|v| v.trim().trim_start_matches('v'))
        .filter(|v| !v.is_empty())
}

/// The short commit this build came from, if stamped.
pub fn commit() -> Option<&'static str> {
    option_env!("OPENDTF_BUILD_COMMIT")
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .map(|c| &c[..c.len().min(7)])
}

/// The version to show: `1.0.0-rc.9`, `1.0.0`, or `1.0.0 (dev)`.
pub fn display() -> String {
    match release() {
        Some(v) => v.to_string(),
        None => format!("{CRATE_VERSION} (dev)"),
    }
}

/// [`display`] plus the commit when known: `1.0.0-rc.9 (a1b2c3d)`.
pub fn long() -> String {
    match commit() {
        Some(c) => format!("{} ({c})", display()),
        None => display(),
    }
}

/// [`long`] as a `&'static str` (for clap's `--version`).
pub fn long_str() -> &'static str {
    static S: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    S.get_or_init(long)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_never_empty_and_starts_with_the_crate_version_or_a_release() {
        let d = display();
        assert!(!d.is_empty());
        assert!(d.starts_with(release().unwrap_or(CRATE_VERSION)));
        assert!(long().starts_with(&d));
    }
}
