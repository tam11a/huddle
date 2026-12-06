// The version lives in Cargo.toml; these fail when the plugin manifest, the README badge or the changelog falls behind it.
// `scripts/set-version.sh` fixes the first two; docs/releasing.md says how to write the third.

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[test]
fn the_plugin_manifest_has_the_crate_version() {
    let plugin: serde_json::Value = serde_json::from_str(include_str!("../.claude-plugin/plugin.json")).unwrap();
    assert_eq!(plugin["version"], VERSION, ".claude-plugin/plugin.json differs from Cargo.toml; run scripts/set-version.sh");
}

#[test]
fn the_changelog_has_this_version_and_an_unreleased_section() {
    let log = include_str!("../CHANGELOG.md");
    let heading = format!("## [{VERSION}]");
    assert!(log.lines().any(|l| l.starts_with(&heading)), "CHANGELOG.md has no \"{heading}\" section; see docs/releasing.md");
    assert!(log.lines().any(|l| l == "## [Unreleased]"), "CHANGELOG.md has no \"## [Unreleased]\" section to collect the next release's changes");
}

#[test]
fn the_readme_badge_has_the_crate_version() {
    let readme = include_str!("../README.md");
    // shields.io reads `-` as a separator, so a pre-release's `-rc.1` is `--rc.1` in the URL
    let badge = format!("<img alt=\"version {VERSION}\" src=\"https://img.shields.io/badge/version-{}-8839EF?", VERSION.replace('-', "--"));
    assert!(readme.contains(&badge), "README.md's version badge differs from Cargo.toml; run scripts/set-version.sh");
}
