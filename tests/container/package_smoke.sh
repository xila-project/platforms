#!/usr/bin/env bash
# Signs a local package, installs it with the runtime image, then runs its guest.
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
archive() {
  tar --directory="$work/content" --format=ustar --owner=0 --group=0 --numeric-owner \
    --mtime=@0 --mode=0644 --create --file="$work/input/$1" "${@:2}" "$guest"
}
archive unsigned.xpk .xila/manifest.json

# The private keys are new for each run. They stay outside the checkout and the container.
keys="$(mktemp --directory "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/xila-package-smoke.XXXXXX")"
# A public key file is one byte for the Ed25519 suite and the raw key.
tagged_key() {
  printf '\001'
  openssl pkey -in "$1" -pubout -outform DER | tail --bytes=32
}
for name in developer other; do
  openssl genpkey -algorithm ed25519 -out "$keys/$name.pem"
  tagged_key "$keys/$name.pem" >"$work/input/$name.pub"
done
# The signature covers the domain, the tagged key, the 32-bit length and the manifest.
manifest="$work/content/.xila/manifest.json"
size="$(stat --format=%s "$manifest")"
{
  printf 'XILA-PACKAGE-MANIFEST-V2\0'
  cat "$work/input/developer.pub"
  # shellcheck disable=SC2059
  printf "$(printf '\\x%02x\\x%02x\\x%02x\\x%02x' $((size & 255)) $((size >> 8 & 255)) \
    $((size >> 16 & 255)) $((size >> 24 & 255)))"
  cat "$manifest"
} >"$keys/message"
{
  printf '\001'
  openssl pkeyutl -sign -rawin -inkey "$keys/developer.pem" -in "$keys/message"
} >"$work/content/.xila/manifest.sig"
archive signed.xpk .xila/manifest.json .xila/manifest.sig

run_executable() {
  docker run --rm --network none --read-only --tmpfs /tmp:rw,noexec,nosuid,size=16m \
    --mount "type=bind,src=$work/input,dst=/mnt/xila/packages,readonly" \
    --mount "type=bind,src=$work/state,dst=/var/lib/xila" \
    "$image" run --network=none \
    --mount host=/mnt/xila/packages,xila=/packages,ro -- "$@"
}

package=/applications/executables/package
must_refuse() {
  local reason="$1" expected="$2" output
  shift 2
  if output="$(run_executable "$package" install "$@" 2>&1)"; then
    echo "the image installed $reason" >&2
    exit 1
  fi
  if ! grep -F "$expected" <<<"$output"; then
    echo "the image refused $reason for another reason: $output" >&2
    exit 1
  fi
}
must_refuse "a signed package with another key" InvalidSignature \
  /packages/signed.xpk --public-key /packages/other.pub
must_refuse "an unsigned package with a key" MissingSignature \
  /packages/unsigned.xpk --public-key /packages/developer.pub
# Without a key, the command asks the repository of the image, and `--network=none` leaves no client for it.
must_refuse "an unsigned package without a key" \
  "cannot open /devices/network/https_client: Not found" /packages/unsigned.xpk
run_executable "$package" install /packages/signed.xpk --public-key /packages/developer.pub
run_executable "$package" list | grep -F 'dev.xila.runtime-smoke'

status=0
run_executable /applications/executables/wasm \
  "/applications/bundles/dev.xila.runtime-smoke/$guest" fail || status=$?
if [ "$status" -ne 23 ]; then
  echo "the installed guest returned status $status instead of 23" >&2
  exit 1
fi
