#!/usr/bin/env bash
# Verify bundled model assets; the rules are in check_model_licenses.py.
# Usage: check-model-licenses.sh [models-dir]
exec python3 -I "$(dirname "$0")/check_model_licenses.py" "$@"
