#!/bin/sh
# Installs Colchis from its GitHub release.
#   curl -fsSL https://draconitic.com/colchis/install.sh | sh
# COLCHIS_BIN_DIR chooses the folder, COLCHIS_VERSION a version such as 0.2.0.
set -eu

fail() { echo "colchis: $*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=macos ;;
  *) fail "this script knows Linux and macOS. On Windows: irm https://draconitic.com/colchis/install.ps1 | iex" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=arm64 ;;
  *) fail "there is no build for $(uname -m). With Rust: cargo install --git https://github.com/draconitic-labs/colchis --locked" ;;
esac
# A shell under Rosetta says x86_64 on an Apple silicon Mac.
[ "$os" = macos ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ] && arch=arm64

if [ -n "${COLCHIS_BIN_DIR:-}" ]; then dir=$COLCHIS_BIN_DIR
elif [ "$(id -u)" = 0 ]; then dir=/usr/local/bin
else dir=$HOME/.local/bin
fi
file=colchis-$os-$arch.tar.gz
from=https://github.com/draconitic-labs/colchis/releases
[ -n "${COLCHIS_VERSION:-}" ] && from=$from/download/v$COLCHIS_VERSION || from=$from/latest/download

if has curl; then get() { curl -fsSL --retry 2 -o "$2" "$1"; }
elif has wget; then get() { wget -qO "$2" "$1"; }
else fail "curl or wget is needed"
fi
if has sha256sum; then sum() { sha256sum "$1"; }
elif has shasum; then sum() { shasum -a 256 "$1"; }
else fail "sha256sum or shasum is needed"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
get "$from/$file" "$tmp/$file" || fail "could not download $from/$file"
get "$from/$file.sha256" "$tmp/sum" || fail "could not download the checksum"
[ "$(sum "$tmp/$file" | cut -d' ' -f1)" = "$(cut -d' ' -f1 "$tmp/sum")" ] || fail "the checksum of $file does not match"
tar -xzf "$tmp/$file" -C "$tmp" colchis
mkdir -p "$dir"
mv -f "$tmp/colchis" "$dir/colchis"

name=colchis
case ":$PATH:" in
  *":$dir:"*) ;;
  *) name=$dir/colchis; note="$dir is not on your PATH." ;;
esac
cat <<END
$("$dir/colchis" --version) is in $dir. ${note:-}

  $name https://www.rfc-editor.org/rfc/rfc9110.html --find "what does 422 mean"
  $name get pypi.package numpy

For an agent:

  claude mcp add -s user colchis -- $name mcp
  codex mcp add colchis -- $name mcp
END
