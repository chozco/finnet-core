#!/usr/bin/env bash
# Installs the wheel of a folder in a clean environment of each Python, and runs the tests of the module.
# Usage: .github/test-wheel.sh <folder with one wheel>
set -euo pipefail
folder="$1"
if [ -f target/release/finnet-cli ]; then chmod +x target/release/finnet-cli; fi
for version in 3.12 3.13 3.14 3.15; do
  echo "=== Python $version ==="
  rm -rf .venv-test
  uv venv .venv-test --python "$version"
  python=".venv-test/bin/python"
  [ -x "$python" ] || python=".venv-test/Scripts/python.exe"
  "$python" - "$folder" <<'PY'
import hashlib, pathlib, sys
(wheel,) = pathlib.Path(sys.argv[1]).glob("*.whl")
digest = hashlib.sha256(wheel.read_bytes()).hexdigest()
pathlib.Path("wheel-req.txt").write_text(f"./{wheel.as_posix()} --hash=sha256:{digest}\n")
PY
  uv pip install --python .venv-test --only-binary :all: --require-hashes -r tests/python/requirements.txt
  uv pip install --python .venv-test --no-deps --only-binary :all: --require-hashes -r wheel-req.txt
  "$python" -m pytest tests/python
done
