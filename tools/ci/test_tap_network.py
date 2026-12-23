"""Tests of tools/dev/tap_network.sh with fake `sudo`, `ip`, `iptables` and `sysctl`.

No command changes the network of the host.
"""

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools" / "dev" / "tap_network.sh"

# The fake commands keep one line for each rule and for the interface in $STATE.
FAKES = {
    "sudo": 'exec "$@"',
    "sysctl": "true",
    "ip": '''
case "$1 $2" in
    "link show") grep -qx interface "$STATE" ;;
    "tuntap add") echo interface >> "$STATE" ;;
    "tuntap del") sed -i '/^interface$/d' "$STATE" ;;
esac''',
    "iptables": '''
table=filter
if [ "$1" = -t ]; then table=$2; shift 2; fi
action=$1
shift
entry="$table $*"
case "$action" in
    -C) grep -qxF -- "$entry" "$STATE" ;;
    -A|-I) echo "$entry" >> "$STATE" ;;
    -D) awk -v entry="$entry" '$0 != entry' "$STATE" > "$STATE.new"; mv "$STATE.new" "$STATE" ;;
esac''',
}


class TapNetwork(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.state = self.directory / "state"
        self.state.write_text("")
        for name, body in FAKES.items():
            (self.directory / name).write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
            (self.directory / name).chmod(0o755)

    def run_script(self, *arguments):
        subprocess.run(
            ["bash", str(SCRIPT), *arguments], check=True, capture_output=True,
            env=os.environ | {
                "PATH": f"{self.directory}:{os.environ['PATH']}",
                "STATE": str(self.state), "USER": "someone",
            },
        )
        return self.state.read_text().splitlines()

    def test_a_second_setup_adds_nothing_and_teardown_removes_all(self):
        first = self.run_script("setup")
        self.assertEqual(first, [
            "interface",
            "nat POSTROUTING -s 192.168.69.0/24 ! -o xila0 -j MASQUERADE",
            "filter FORWARD -i xila0 -j ACCEPT",
            "filter FORWARD -o xila0 -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT",
        ])
        self.assertEqual(self.run_script("setup"), first)
        self.assertEqual(self.run_script("teardown"), [])
        self.assertEqual(self.run_script("teardown"), [])

    def test_an_interface_of_another_name(self):
        self.assertIn("filter FORWARD -i tap7 -j ACCEPT", self.run_script("setup", "tap7"))


if __name__ == "__main__":
    unittest.main()
