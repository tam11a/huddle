#!/bin/sh
# Keeps huddle's version in one place: Cargo.toml's [package] version is the source, and this copies it to Cargo.lock,
# .claude-plugin/plugin.json and the version badge in README.md. Runs in sh, bash, zsh and Git Bash on Windows.
#
#   scripts/set-version.sh 0.8.0   set the version to 0.8.0 everywhere
#   scripts/set-version.sh         copy Cargo.toml's version to the others (after editing it by hand)
#   scripts/set-version.sh --check exit 1 if they differ (what CI checks)
set -eu
cd "$(dirname "$0")/.."

cargo_version() {
    # the first `version = "…"` line is [package]'s
    sed -n 's/^version = "\([^"]*\)"[[:space:]]*$/\1/p' Cargo.toml | head -n 1
}
plugin_version() {
    sed -n 's/^[[:space:]]*"version": "\([^"]*\)".*/\1/p' .claude-plugin/plugin.json | head -n 1
}
# The README badge: <img alt="version 1.2.3" src="https://img.shields.io/badge/version-1.2.3-8839EF?...">. shields.io
# reads `-` as a separator, so a pre-release's `-rc.1` is written `--rc.1` in the URL.
badge_version() {
    sed -n 's/.*<img alt="version \([^"]*\)" src="https:\/\/img\.shields\.io\/badge\/version-.*/\1/p' README.md | head -n 1
}
badge_url_version() {
    sed -n 's/.*src="https:\/\/img\.shields\.io\/badge\/version-\(.*\)-8839EF?.*/\1/p' README.md | head -n 1
}
shields() {
    printf '%s\n' "$1" | sed 's/-/--/g'
}

case "${1:-}" in
--check)
    cargo=$(cargo_version)
    plugin=$(plugin_version)
    badge=$(badge_version)
    badge_url=$(badge_url_version)
    if [ "$cargo" != "$plugin" ]; then
        echo "version mismatch: Cargo.toml $cargo, .claude-plugin/plugin.json $plugin; run scripts/set-version.sh" >&2
        exit 1
    fi
    if [ "$cargo" != "$badge" ] || [ "$(shields "$cargo")" != "$badge_url" ]; then
        echo "version mismatch: Cargo.toml $cargo, README.md badge \"$badge\" ($badge_url); run scripts/set-version.sh" >&2
        exit 1
    fi
    echo "huddle $cargo: Cargo.toml, .claude-plugin/plugin.json and the README badge agree"
    exit 0
    ;;
-*)
    echo "usage: scripts/set-version.sh [1.2.3 | --check]" >&2
    exit 2
    ;;
"") ;;
*)
    if ! printf '%s\n' "$1" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$'; then
        echo "error: \"$1\" isn't a version like 1.2.3 or 1.2.3-rc.1" >&2
        exit 2
    fi
    old=$(cargo_version)
    # replace only the first version line, [package]'s, and keep the file otherwise as it is
    awk -v new="$1" '!done && /^version = "/ { print "version = \"" new "\""; done = 1; next } { print }' Cargo.toml >Cargo.toml.tmp
    mv Cargo.toml.tmp Cargo.toml
    echo "Cargo.toml: $old -> $1"
    ;;
esac

version=$(cargo_version)
[ -n "$version" ] || { echo "error: no version in Cargo.toml" >&2; exit 1; }
# Cargo.lock: let cargo write huddle's own entry, without touching any dependency or the network
if command -v cargo >/dev/null 2>&1; then
    cargo update --workspace --offline --quiet
else
    echo "warning: cargo isn't on PATH, so Cargo.lock wasn't updated; run cargo build before committing" >&2
fi
sed "s/^\([[:space:]]*\"version\": \"\)[^\"]*\"/\1$version\"/" .claude-plugin/plugin.json >.claude-plugin/plugin.json.tmp
mv .claude-plugin/plugin.json.tmp .claude-plugin/plugin.json
if [ -z "$(badge_version)" ]; then
    echo "error: README.md has no version badge (<img alt=\"version …\" src=\"https://img.shields.io/badge/version-…-8839EF?…\">)" >&2
    exit 1
fi
url=$(shields "$version")
sed -e "s/\(<img alt=\"version \)[^\"]*\(\" src=\"https:\/\/img\.shields\.io\/badge\/version-\).*\(-8839EF?\)/\1$version\2$url\3/" README.md >README.md.tmp
mv README.md.tmp README.md
echo "huddle $version: Cargo.toml, Cargo.lock, .claude-plugin/plugin.json and the README badge"
