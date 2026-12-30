#!/usr/bin/env bash
# Installs the apt packages of the mise environments in $1, for example `ci,host`.
#
# The package mirror of a GitHub runner is sometimes very slow (#648). On a runner,
# each download attempt has a time limit, and apt continues a partial file. The
# installation has no limit, because nothing must interrupt dpkg.
set -euo pipefail

environments=$1

apply() { mise -E "$environments" bootstrap packages apply --manager apt --yes "$@"; }

if [[ ${GITHUB_ACTIONS:-} != true ]]; then
    apply --update
    exit
fi

missing=$(mise -E "$environments" bootstrap packages status --json |
    jq -r '.apt.packages[] | select(.state != "installed") | .package')
[[ -n $missing ]] || exit 0

download() {
    local attempt
    for attempt in 1 2 3 4; do
        if sudo timeout --kill-after=10 180 apt-get "$@"; then
            return
        fi
        echo "::warning::apt-get $1 attempt $attempt of 4 failed or took more than 3 minutes"
        # Without the Azure line, apt uses the next mirror of the runner image.
        if [[ -f /etc/apt/apt-mirrors.txt ]]; then
            sudo sed -i '/azure\.archive/d' /etc/apt/apt-mirrors.txt
        fi
    done
    return 1
}

download update
# shellcheck disable=SC2086 # one argument for each package
download install --download-only --yes -- $missing
apply
