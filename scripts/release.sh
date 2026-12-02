#!/bin/sh
# Builds dist/TinyVox.dmg to share: the app and an Applications link to drag it onto.
set -eu
cd "$(dirname "$0")/.."

scripts/bundle.sh
stage=$(mktemp -d)
cp -R dist/TinyVox.app "$stage/"
ln -s /Applications "$stage/Applications"
rm -f dist/TinyVox.dmg
hdiutil create -volname TinyVox -srcfolder "$stage" -fs HFS+ -format ULFO -ov dist/TinyVox.dmg >/dev/null
rm -rf "$stage"
echo dist/TinyVox.dmg
