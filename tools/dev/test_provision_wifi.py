"""Serial prompt fixtures. The tests never open a port."""

import unittest
from unittest.mock import patch

from provision_wifi import ProvisioningError, authenticate, provision, read_single_line


class AuthenticationTests(unittest.TestCase):
    def run_login(self, responses, require_first=False):
        with patch("provision_wifi.read_for", return_value=b"User name: "), patch(
            "provision_wifi.send", side_effect=responses
        ) as send:
            authenticate(None, "test_user", "fixture", require_first)
            return [call.args[1] for call in send.call_args_list]

    def test_existing_account(self):
        self.assertEqual(
            self.run_login([b"Password: ", b"user@xila:/$ "]),
            ["test_user", "fixture"],
        )

    def test_first_account(self):
        self.assertEqual(
            self.run_login(
                [b"New password: ", b"Confirm the new password: ", b"user@xila:/$ "],
                require_first=True,
            ),
            ["test_user", "fixture", "fixture"],
        )

    def test_unexpected_prompt_stops_before_sending_a_password(self):
        with patch("provision_wifi.read_for", return_value=b"User name: "), patch(
            "provision_wifi.send", return_value=b"user@xila:/$ "
        ) as send:
            with self.assertRaises(ProvisioningError):
                authenticate(None, "test_user", "fixture", False)
            send.assert_called_once()


class ConnectionTests(unittest.TestCase):
    def run_provisioning(self, replies, network_name="x" * 8):
        with patch("provision_wifi.open_raw_port"), patch(
            "provision_wifi.send", side_effect=replies
        ) as send:
            provision(None, "test_user", "", False, True, network_name, "z" * 8)
            return [call.args[1] for call in send.call_args_list]

    def test_password_is_sent_after_the_wifi_prompt_only(self):
        commands = self.run_provisioning([
            b"Password for x: ",
            b"root@xila:/$ ",
            b"0 XILA_WIFI_CONNECTED\r\nroot@xila:/$ ",
        ])
        self.assertEqual(len(commands), 3)
        self.assertTrue(commands[0].startswith("wifi -- connect "))
        self.assertTrue(commands[1] == "z" * 8)
        self.assertNotIn("z" * 8, commands[0])

    def test_open_network_can_finish_without_a_password_prompt(self):
        commands = self.run_provisioning([
            b"root@xila:/$ ",
            b"0 XILA_WIFI_CONNECTED\r\nroot@xila:/$ ",
        ])
        self.assertEqual(len(commands), 2)
        self.assertFalse(any("z" * 8 in command for command in commands))

    def test_failed_connection_cannot_report_success(self):
        with self.assertRaisesRegex(ProvisioningError, "Wi-Fi command failed"):
            self.run_provisioning([
                b"root@xila:/$ ",
                b"1 XILA_WIFI_CONNECTED\r\nroot@xila:/$ ",
            ])

    def test_dash_prefixed_network_name_ends_option_parsing(self):
        commands = self.run_provisioning([
            b"root@xila:/$ ",
            b"0 XILA_WIFI_CONNECTED\r\nroot@xila:/$ ",
        ], network_name="-fixture")
        self.assertEqual(commands[0], "wifi -- connect '-fixture'")

    def test_failed_connection_closes_both_shells(self):
        with patch("provision_wifi.open_raw_port"), patch(
            "provision_wifi.authenticate"
        ), patch("provision_wifi.send", side_effect=[
            b"[sudo] Password for test_user: ",
            b"root@xila:/$ ",
            b"root@xila:/$ ",
            b"1 XILA_WIFI_CONNECTED\r\nroot@xila:/$ ",
            b"test_user@xila:/$ ",
            b"User name: ",
        ]) as send:
            with self.assertRaisesRegex(ProvisioningError, "Wi-Fi command failed"):
                provision(None, "test_user", "fixture", False, False, "x" * 8, "z" * 8)
            self.assertEqual(send.call_args_list[0].args[1], "sudo /system/executables/command_line_shell")
            self.assertEqual([call.args[1] for call in send.call_args_list[-2:]], ["exit", "exit"])

    def test_secret_file_accepts_crlf(self):
        from io import StringIO

        with patch("pathlib.Path.open", return_value=StringIO("fixture\r\n")):
            from pathlib import Path
            self.assertEqual(read_single_line(Path("fixture"), "passphrase"), "fixture")
