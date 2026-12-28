#!/bin/sh
# Install a release build under a prefix, such as ~/.local or /usr.
# README, the release workflow, and the Flatpak all use this one list.
set -eu

prefix=${1:?usage: scripts/install.sh PREFIX}
cd "$(dirname "$0")/.."
id=io.github.virinvictus.Commonplace
built=${CARGO_TARGET_DIR:-target}/release

put() { install -Dm644 "$1" "$prefix/share/$2"; }

for program in commonplace commonplace-cli; do
    install -Dm755 "$built/$program" "$prefix/bin/$program"
done

put data/$id.desktop applications/$id.desktop
put data/$id.metainfo.xml metainfo/$id.metainfo.xml
put data/icons/hicolor/scalable/apps/$id.svg icons/hicolor/scalable/apps/$id.svg
put data/icons/hicolor/symbolic/apps/$id-symbolic.svg icons/hicolor/symbolic/apps/$id-symbolic.svg
for size in 128x128 256x256; do
    put data/icons/hicolor/$size/apps/$id.png icons/hicolor/$size/apps/$id.png
done

put LICENSE licenses/commonplace/LICENSE
put crates/commonplace/assets/fonts/SourceSerif4-LICENSE.md licenses/commonplace/SourceSerif4-LICENSE.md
for library in highlight KaTeX Mermaid; do
    put crates/commonplace/assets/preview/LICENSE-$library licenses/commonplace/LICENSE-$library
done

completions() {
    mkdir -p "$(dirname "$prefix/share/$2")"
    "$built/commonplace-cli" completions "$1" > "$prefix/share/$2"
}
completions bash bash-completion/completions/commonplace-cli
completions zsh zsh/site-functions/_commonplace-cli
completions fish fish/vendor_completions.d/commonplace-cli.fish
