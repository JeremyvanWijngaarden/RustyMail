#!/bin/sh
# Packs target/release/RustyMail as an AppImage and a Flatpak bundle into dist/.
# Needs appimagetool (or $APPIMAGETOOL) and flatpak-builder (or $FLATPAK_BUILDER) with Flathub as a remote.
set -eu
cd "$(dirname "$0")/.."
id=io.github.JeremyvanWijngaarden.RustyMail
work=target/packaging
rm -rf "$work" && mkdir -p "$work" dist

app="$work/AppDir"
install -Dm755 target/release/RustyMail "$app/usr/bin/rustymail"
install -Dm644 packaging/rustymail.desktop "$app/rustymail.desktop"
ln -s usr/bin/rustymail "$app/AppRun"
install -Dm644 assets/icon.png "$app/rustymail.png" # appimagetool makes .DirIcon only from a PNG
# Extract-and-run: CI runners have no FUSE.
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 ${APPIMAGETOOL:-appimagetool} "$app" dist/rustymail-x86_64.AppImage

${FLATPAK_BUILDER:-flatpak-builder} --user --install-deps-from=flathub --force-clean --disable-rofiles-fuse \
  --state-dir="$work/flatpak-state" --repo="$work/repo" "$work/flatpak" "packaging/flatpak/$id.yml"
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  "$work/repo" dist/rustymail-x86_64.flatpak "$id"
