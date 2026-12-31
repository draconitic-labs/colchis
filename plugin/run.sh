#!/bin/sh
# Starts the Colchis MCP server: the installed program, or this plugin's own copy, which the
# first start fetches from the GitHub release.
set -eu
version=0.3.1
if command -v colchis >/dev/null 2>&1; then exec colchis mcp; fi
dir=${CLAUDE_PLUGIN_DATA:-${PLUGIN_DATA:-${XDG_DATA_HOME:-$HOME/.local/share}/colchis}}/$version
[ -x "$dir/colchis" ] || COLCHIS_VERSION=$version COLCHIS_BIN_DIR=$dir sh "$(dirname "$0")/install.sh" >&2
exec "$dir/colchis" mcp
