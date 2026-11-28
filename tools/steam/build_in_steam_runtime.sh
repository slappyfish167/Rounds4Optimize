#!/usr/bin/env bash
# Build the Linux depot inside Valve's Steam Runtime 3 ("sniper") SDK image so the
# binary runs on every Steam Linux install (including Steam Deck) instead of
# depending on the build machine's glibc. Needs Docker or Podman.
set -euo pipefail
cd "$(dirname "$0")/../.."
IMAGE=registry.gitlab.steamos.cloud/steamrt/sniper/sdk:latest
RUNTIME=$(command -v podman || command -v docker)
"$RUNTIME" run --rm -t -v "$(pwd)":/src -w /src \
  -e STACKSHOT_STEAM_APPID="${STACKSHOT_STEAM_APPID:-}" \
  "$IMAGE" bash -lc 'curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal && . "$HOME/.cargo/env" && tools/steam/package.sh'
