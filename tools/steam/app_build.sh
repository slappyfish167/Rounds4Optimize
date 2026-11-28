#!/usr/bin/env bash
# Generate the SteamPipe build script for the folders made by package.sh and
# (optionally) upload it with steamcmd.
#
#   tools/steam/app_build.sh APPID LINUX_DEPOT WINDOWS_DEPOT [MACOS_DEPOT]
#   STEAM_BUILD_USER=builder tools/steam/app_build.sh ... --upload
#
# Depots whose dist/<platform> folder doesn't exist are left out. The build is
# uploaded but not set live: promote it in the Steamworks partner site.
set -euo pipefail
cd "$(dirname "$0")/../.."
APPID="$1"; LINUX="$2"; WINDOWS="$3"; MACOS="${4:-}"
UPLOAD=0; for a in "$@"; do [[ "$a" == "--upload" ]] && UPLOAD=1; done
[[ "$MACOS" == "--upload" ]] && MACOS=""

OUT=dist/steampipe
mkdir -p "$OUT/output"
depot() { # id platform
  [[ -n "$1" && -d "dist/$2" ]] || return 0
  cat <<VDF
		"$1"
		{
			"FileMapping"
			{
				"LocalPath"	"$2/*"
				"DepotPath"	"."
				"recursive"	"1"
			}
			"FileExclusion"	"*.pdb"
		}
VDF
}
{
cat <<VDF
"AppBuild"
{
	"AppID"	"$APPID"
	"Desc"	"Stackshot $(git rev-parse --short HEAD 2>/dev/null || echo local)"
	"ContentRoot"	"$(pwd)/dist/"
	"BuildOutput"	"$(pwd)/$OUT/output/"
	"SetLive"	""
	"Depots"
	{
VDF
depot "$LINUX" linux
depot "$WINDOWS" windows
depot "$MACOS" macos
cat <<VDF
	}
}
VDF
} > "$OUT/app_build_$APPID.vdf"
echo "wrote $OUT/app_build_$APPID.vdf"

if [[ "$UPLOAD" == 1 ]]; then
  : "${STEAM_BUILD_USER:?set STEAM_BUILD_USER (a Steam account with build rights; steamcmd asks for the password / Steam Guard)}"
  steamcmd +login "$STEAM_BUILD_USER" +run_app_build "$(pwd)/$OUT/app_build_$APPID.vdf" +quit
fi
