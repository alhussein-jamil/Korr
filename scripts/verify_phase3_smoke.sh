#!/bin/sh
# Phase 3 smoke: transpile 100 real Rust files from the local cargo registry.
set -eu
cd "$(dirname "$0")/.."
cargo run -p korr-transpile --offline --quiet --bin korr-dataset -- smoke
