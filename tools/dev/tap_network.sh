#!/usr/bin/env bash
# Prepares or removes the host side of the TAP network of the native example:
# the interface, its host addresses, IPv4 forwarding, one NAT rule and two
# FORWARD rules. Each privileged command runs with sudo. The setup does not
# persist across restarts of the host.
#
#   tools/dev/tap_network.sh setup|teardown [INTERFACE]
#
# `teardown` removes the rules and the interface. It leaves IPv4 forwarding
# enabled, because other software of the host can need it.
set -euo pipefail

if [[ ${1:-} != setup && ${1:-} != teardown ]] || (( $# > 2 )); then
    echo "Usage: $0 setup|teardown [INTERFACE]" >&2
    exit 2
fi
action=$1
interface=${2:-xila0}
network=192.168.69.0/24
# The host addresses. The routes of Xila use them (drivers/std/src/tuntap).
addresses=(192.168.69.100/24 fe80::100/64 fdaa::100/64)

# The rules as arguments of iptables, without the action.
nat_rule=(-t nat POSTROUTING -s "$network" ! -o "$interface" -j MASQUERADE)
outgoing_rule=(FORWARD -i "$interface" -j ACCEPT)
incoming_rule=(FORWARD -o "$interface" -m conntrack --ctstate "RELATED,ESTABLISHED" -j ACCEPT)

# Run iptables with ACTION (-C, -I, -A or -D) on a rule. The chain is the first
# argument, or the third one after `-t TABLE`.
rule() {
    local action=$1
    shift
    if [[ $1 == -t ]]; then
        sudo iptables -t "$2" "$action" "${@:3}"
    else
        sudo iptables "$action" "$@"
    fi
}

exists() {
    ip link show dev "$interface" > /dev/null 2>&1
}

if [[ $action == setup ]]; then
    exists || sudo ip tuntap add dev "$interface" mode tap user "${SUDO_USER:-$USER}"
    for address in "${addresses[@]}"; do
        sudo ip address replace "$address" dev "$interface"
    done
    sudo ip link set "$interface" up
    sudo sysctl -q -w net.ipv4.ip_forward=1
    rule -C "${nat_rule[@]}" 2> /dev/null || rule -A "${nat_rule[@]}"
    # Insert at the top: Docker sets the policy of FORWARD to DROP.
    rule -C "${outgoing_rule[@]}" 2> /dev/null || rule -I "${outgoing_rule[@]}"
    rule -C "${incoming_rule[@]}" 2> /dev/null || rule -I "${incoming_rule[@]}"
    echo "The TAP interface $interface is ready."
else
    for name in nat_rule outgoing_rule incoming_rule; do
        declare -n current=$name
        while rule -C "${current[@]}" 2> /dev/null; do
            rule -D "${current[@]}"
        done
    done
    if exists; then
        sudo ip tuntap del dev "$interface" mode tap
    fi
    echo "Removed the TAP interface $interface and its rules."
fi
