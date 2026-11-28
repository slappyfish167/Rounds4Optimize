#!/usr/bin/env bash
# Build a Steam-ready folder: dist/<platform>/ with the game, the Steamworks
# redistributable next to it, and the shipped mods.
#
#   STACKSHOT_STEAM_APPID=1234560 tools/steam/package.sh            # host platform
#   tools/steam/package.sh x86_64-pc-windows-msvc                   # explicit target (run on that OS)
#
# Without STACKSHOT_STEAM_APPID the build uses 480 (Valve's Spacewar test app).
set -euo pipefail
cd "$(dirname "$0")/../.."

TARGET="${1:-}"
TARGET_ARGS=()
OUT_TRIPLE_DIR="target/release"
if [[ -n "$TARGET" ]]; then
  TARGET_ARGS=(--target "$TARGET")
  OUT_TRIPLE_DIR="target/$TARGET/release"
fi
TRIPLE="${TARGET:-$(rustc -vV | sed -n 's/^host: //p')}"
case "$TRIPLE" in
  *linux*)   PLAT=linux;   EXE=stackshot;     LIB=libsteam_api.so ;;
  *windows*) PLAT=windows; EXE=stackshot.exe; LIB=steam_api64.dll ;;
  *darwin*)  PLAT=macos;   EXE=stackshot;     LIB=libsteam_api.dylib ;;
  *) echo "unsupported target $TRIPLE" >&2; exit 1 ;;
esac

echo "== building $TRIPLE (app id ${STACKSHOT_STEAM_APPID:-480})"
# Shipping profile: no debug info, symbols stripped.
CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=symbols \
  cargo build --release -p stackshot --features steam "${TARGET_ARGS[@]}"

DIST="dist/$PLAT"
rm -rf "$DIST"
mkdir -p "$DIST/mods"
cp "$OUT_TRIPLE_DIR/$EXE" "$DIST/"
# The Steamworks redistributable that steamworks-sys linked against.
SDK_LIB=$(find "$OUT_TRIPLE_DIR/build" -path "*steamworks-sys-*/out/$LIB" | head -n1)
[[ -n "$SDK_LIB" ]] || { echo "could not find $LIB in the build output" >&2; exit 1; }
cp "$SDK_LIB" "$DIST/"
# Shipped mods: runtime files only (no script sources / build output).
for m in mods/examples/*/; do
  name=$(basename "$m")
  mkdir -p "$DIST/mods/$name"
  for part in mod.toml cards maps vfx shaders scripts preview.png; do
    [[ -e "$m$part" ]] && cp -r "$m$part" "$DIST/mods/$name/"
  done
done
cp README.md MODDING.md NETCODE.md STEAM.md "$DIST/" 2>/dev/null || true
echo "== $DIST:"
ls -la "$DIST"
