"""Serial shell login fixtures. The tests never open a port."""

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from serial_shell import ShellError, log_in, main, read_secret, redact


class LoginTests(unittest.TestCase):
    def run_login(self, responses, user="test_user", password="fixture"):
        with patch("serial_shell.read_for", return_value=b"User name: "), patch(
            "serial_shell.send", side_effect=responses
        ) as send:
            log_in(None, user, password)
            return [call.args[1] for call in send.call_args_list]

    def test_existing_account(self):
        self.assertEqual(
            self.run_login([b"Password: ", b"user@xila:/$ "]),
            ["test_user", "fixture"],
        )

    def test_first_account_sets_and_confirms_the_password(self):
        self.assertEqual(
            self.run_login([b"New password: ", b"Confirm the new password: ", b"user@xila:/$ "]),
            ["test_user", "fixture", "fixture"],
        )

    def test_unexpected_prompt_stops_before_sending_a_password(self):
        with patch("serial_shell.read_for", return_value=b"User name: "), patch(
            "serial_shell.send", return_value=b"user@xila:/$ "
        ) as send:
            with self.assertRaises(ShellError):
                log_in(None, "test_user", "fixture", timeout=0)
            send.assert_called_once()

    def test_login_times_out_without_a_user_name_prompt(self):
        with patch("serial_shell.read_for", return_value=b""), patch(
            "serial_shell.send"
        ) as send, self.assertRaises(ShellError):
            log_in(None, "test_user", "fixture", timeout=0)
        send.assert_not_called()


class AccountNameTests(unittest.TestCase):
    def test_names_without_a_leading_ascii_letter_are_refused(self):
        for name in ("_x", "1x"):
            argv = [
                "serial_shell.py",
                "--user",
                name,
                "--password-file",
                "password.txt",
                "/dev/null",
            ]
            with patch("sys.argv", argv), self.assertRaises(SystemExit) as context:
                main()
            self.assertIn("Invalid account name", str(context.exception))


class SecretTests(unittest.TestCase):
    def test_password_is_redacted_from_the_transcript(self):
        self.assertEqual(redact("Password: \r\nsecret-value\r\n", "secret-value"), "Password: \r\n********\r\n")

    def test_empty_password_leaves_the_transcript_alone(self):
        self.assertEqual(redact("transcript", ""), "transcript")

    def test_secret_file_accepts_crlf(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "password.txt"
            path.write_bytes(b"fixture\r\n")
            self.assertEqual(read_secret(path, "account password"), "fixture")

    def test_missing_secret_file_is_an_error_without_its_name(self):
        with self.assertRaises(ShellError) as context:
            read_secret(Path("/nonexistent/password.txt"), "account password")
        self.assertNotIn("nonexistent", str(context.exception))


if __name__ == "__main__":
    unittest.main()
