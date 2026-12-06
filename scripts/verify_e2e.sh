#!/bin/sh
# Final end-to-end verification gate for Korr (Phases 1-4 + 5 E2E checks).
set -eu
cd "$(dirname "$0")/.."

scripts/verify_phase1.sh
scripts/verify_phase2.sh
scripts/verify_phase3.sh
scripts/verify_phase4.sh
ml/.venv/bin/python scripts/e2e_runner.py
echo "verify_e2e PASS"
