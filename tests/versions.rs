// The version lives in Cargo.toml; these fail when the plugin manifest or the changelog falls behind it.
// `scripts/set-version.sh` fixes the first; docs/releasing.md says how to write the second.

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
