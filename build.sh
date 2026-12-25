#!/bin/sh
# Build gently: low priority, few jobs, a memory cap.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/cargo-targets/colchis}"
exec systemd-run --user --scope -q -p MemoryMax=3G -p CPUWeight=20 nice -n 15 cargo "$@" -j 3
