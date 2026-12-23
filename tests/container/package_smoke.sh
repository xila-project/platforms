#!/usr/bin/env bash
# Installs a local package with the runtime image, then runs its guest.
# Usage: package_smoke.sh <image> <runtime-smoke.wasm>
set -euo pipefail

image="$1"
work="$PWD/runtime-package"
guest=executables/runtime-smoke.wasm
mkdir -p "$work/content/.xila" "$work/content/executables" "$work/input" "$work/state"
chmod 0777 "$work/state"
cp "$2" "$work/content/$guest"

# The installer accepts only the canonical form of the manifest: this order and no spaces.
jq --null-input --compact-output --join-output \
  --argjson size "$(stat --format=%s "$work/content/$guest")" \
  --arg hash "$(sha256sum "$work/content/$guest" | cut -d' ' -f1)" \
  --arg path "$guest" \
  '{"$schema": "https://raw.githubusercontent.com/xila-project/package_manager/main/schemas/package-manifest.schema.json",
    format_version: 4, name: "dev.xila.runtime-smoke", version: "0.1.0",
    target: "wasm32-wasip1", xila_version: "0.1", capabilities: [],
    files: [{path: $path, size: $size, sha256: $hash}],
    metadata: {summary: "Runtime image test.", license: "Apache-2.0",
      source: "https://github.com/xila-project/platforms", homepage: null, author: null}}' \
  >"$work/content/.xila/manifest.json"
tar --directory="$work/content" --format=ustar --owner=0 --group=0 --numeric-owner \
  --mtime=@0 --mode=0644 --create --file="$work/input/smoke.xpk" .xila/manifest.json "$guest"

run_executable() {
  docker run --rm --network none --read-only --tmpfs /tmp:rw,noexec,nosuid,size=16m \
    --mount "type=bind,src=$work/input,dst=/mnt/xila/packages,readonly" \
    --mount "type=bind,src=$work/state,dst=/var/lib/xila" \
    "$image" run --network=none \
    --mount host=/mnt/xila/packages,xila=/packages,ro -- "$@"
}

package=/applications/executables/package
if run_executable "$package" install /packages/smoke.xpk; then
  echo "the image installed an unsigned package without --allow-untrusted" >&2
  exit 1
fi
run_executable "$package" install /packages/smoke.xpk --allow-untrusted
run_executable "$package" list | grep -F 'dev.xila.runtime-smoke'

status=0
run_executable /applications/executables/wasm \
  "/applications/bundles/dev.xila.runtime-smoke/$guest" fail || status=$?
if [ "$status" -ne 23 ]; then
  echo "the installed guest returned status $status instead of 23" >&2
  exit 1
fi
