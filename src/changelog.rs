//! The version shown to people and the release notes behind Settings → What's new.
//! Cargo.toml's package version is the single source; CHANGELOG.md is built in, so the
//! notes work offline.

/// Twyn's version, from Cargo.toml.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The public changelog, newest release first.
pub const CHANGELOG: &str = include_str!("../CHANGELOG.md");

/// The newest release: its heading (without "## ") and the notes under it.
#[cfg(test)]
fn newest() -> Option<(&'static str, &'static str)> {
    let start = CHANGELOG.find("\n## ")? + 1;
    let rest = &CHANGELOG[start + 3..];
    let (heading, body) = rest.split_once('\n').unwrap_or((rest, ""));
    let end = body.find("\n## ").unwrap_or(body.len());
    Some((heading.trim(), body[..end].trim()))
}

#[test]
fn newest_release_matches_cargo_version() {
    let (heading, notes) = newest().expect("CHANGELOG.md has a '## <version>' heading");
    let version = heading.split_whitespace().next().unwrap_or_default();
    assert_eq!(
        version, VERSION,
        "newest CHANGELOG.md heading must be the Cargo.toml version"
    );
    assert!(
        notes.lines().any(|l| l.trim_start().starts_with("- ")),
        "the newest release needs at least one note"
    );
}
