#!/usr/bin/env bash
# Build the working paper: regenerate its tables and numbers from risk/, check them, compile the PDF.
# Usage: paper/build.sh            (tables + PDF)
#        paper/build.sh --check    (fail if paper/generated/ is stale; no PDF)
set -euo pipefail
cd "$(dirname "$0")"

python=python3
if ! "$python" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)' 2>/dev/null; then
  echo "build.sh: Python 3.11 or later is needed as python3" >&2
  exit 2
fi
if [[ "${1:-}" == "--check" ]]; then
  exec "$python" scripts/make_tables.py --check
fi
"$python" scripts/make_tables.py
"$python" -m unittest discover -s tests
tectonic -X compile vigil-paper.tex
echo "build.sh: wrote paper/vigil-paper.pdf"
