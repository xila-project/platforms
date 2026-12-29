"""Serial shell login fixtures. The tests never open a port."""

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from serial_shell import ShellError, log_in, main, read_secret, redact, wait_for_prompt


class LoginTests(unittest.TestCase):
    def run_login(self, responses, user="test_user", password="fixture", require_first=False):
        with patch("serial_shell.read_for", return_value=b"User name: "), patch(
            "serial_shell.send", side_effect=responses
        ) as send:
            log_in(None, user, password, require_first=require_first)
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


    def test_an_existing_account_stops_before_the_password_on_a_first_login(self):
        with patch("serial_shell.read_for", return_value=b"User name: "), patch(
            "serial_shell.send", return_value=b"Password: "
        ) as send, self.assertRaisesRegex(ShellError, "already exists"):
            log_in(None, "test_user", "fixture", require_first=True)
        send.assert_called_once()

    def test_refused_login(self):
        with self.assertRaisesRegex(ShellError, "login failed"):
            self.run_login([b"Password: ", b"User name: "])

    def test_late_login_is_closed_and_the_error_does_not_quote_the_console(self):
        from itertools import count

        with patch("serial_shell.read_for", return_value=b"User name: "), patch(
            "serial_shell.send", side_effect=[b"Password: ", b"echo of fixture", b""]
        ) as send, patch("serial_shell.time.monotonic", side_effect=count(step=20)):
            with self.assertRaisesRegex(ShellError, "expected prompt") as context:
                log_in(None, "test_user", "fixture")
        self.assertNotIn("fixture", str(context.exception))
        self.assertEqual(send.call_args.args[1], "exit")

    def test_the_kept_reply_has_a_limit_unless_the_caller_wants_all_of_it(self):
        for limit, length in ((1024, 1024), (None, 5000)):
            with patch("serial_shell.read_for", return_value=b"User name: "):
                _, kept = wait_for_prompt(None, b"x" * 5000, ("User name: ",), limit=limit)
            self.assertEqual(len(kept), length + len(b"User name: "))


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
