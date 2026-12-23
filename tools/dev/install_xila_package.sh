#!/usr/bin/env bash
# Install the xila-package command line of the package_manager commit that
# Cargo.lock locks, and print the path of the program.
set -euo pipefail

platforms="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
revision="$("$platforms/tools/dev/uv_run.sh" python "$platforms/tools/ci/locked_revision.py" package_manager)"
revision="${revision#revision=}"
if [[ ! "$revision" =~ ^[0-9a-f]{40}$ ]]; then
  echo "cannot determine the locked package_manager revision" >&2
  exit 1
fi
root="$platforms/target/tools/xila-package-$revision"
if [[ ! -x "$root/bin/xila-package" ]]; then
  # Own target directory: a shared CARGO_TARGET_DIR/build.target-dir can hold
  # stale artifacts from other package_manager revisions.
  CARGO_TARGET_DIR="$root/target" cargo install --locked --root "$root" \
    --git https://github.com/xila-project/package_manager --rev "$revision" xila-package-builder >&2
fi
echo "$root/bin/xila-package"
