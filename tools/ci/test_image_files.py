"""Tests of the check of the devices and programs in a board image."""

import contextlib
import io
import subprocess
import unittest
from unittest import mock

import image_files
from size_report import load_budgets
from workflow_jobs import board_jobs

BOARD = "wt32-sc01-plus"
SYMBOLS = """\
42000010 t <terminal::executable::TerminalExecutable as executable::traits::ExecutableTrait>::main
42000020 t <executable::traits::ExecutableWrapper<python::PythonExecutable> as file_system::operations::base::DirectBaseOperations>::control
42000030 t <drivers_peripherals::mount::PeripheralDevice<drivers_peripherals::pwm::PwmHandle<drivers_espressif::pwm::EspPwm>> as file_system::operations::character::DirectCharacterDevice>::read
42000040 t <drivers_shared::devices::http::HttpDevice<!> as file_system::operations::base::DirectBaseOperations>::close
42000050 t <dyn file_system::operations::base::BaseOperations as file_system::operations::base::BaseOperations>::close
42000060 t <settings::SettingsExecutable>::draw
42000070 t core::ptr::drop_glue::<python::PythonExecutable>
"""


class ImageFilesTests(unittest.TestCase):
    def run_check(self, symbols):
        output, errors = io.StringIO(), io.StringIO()
        result = subprocess.CompletedProcess([], 0, stdout=symbols)
        with (
            mock.patch.object(image_files.subprocess, "run", return_value=result),
            contextlib.redirect_stdout(output), contextlib.redirect_stderr(errors),
        ):
            return image_files.main([BOARD]), output.getvalue(), errors.getvalue()

    def test_only_the_methods_of_a_device_or_a_program_count(self):
        self.assertEqual(image_files.file_types(SYMBOLS), {
            "terminal::TerminalExecutable", "python::PythonExecutable",
            "drivers_peripherals::PwmHandle", "drivers_shared::HttpDevice",
        })

    def test_a_lost_program_fails(self):
        expected = image_files.load_expected()[BOARD]
        line = "42000000 t <{} as executable::traits::ExecutableTrait>::main\n"
        symbols = {name: line.format(name) for name in expected}
        self.assertEqual(self.run_check("".join(symbols.values()))[0], 0)
        del symbols["python::PythonExecutable"]
        status, _, errors = self.run_check("".join(symbols.values()) + line.format("new::Program"))
        self.assertEqual(status, 1)
        self.assertEqual(errors, f"Error: the image of {BOARD} has no python::PythonExecutable\n")

    def test_each_reported_espressif_board_has_a_list(self):
        reported = {job["BOARD"] for job in board_jobs().values() if job.get("SIZE_REPORT")}
        self.assertIn(BOARD, reported)
        self.assertEqual(set(image_files.load_expected()), reported)
        self.assertLessEqual(reported, set(load_budgets()))


if __name__ == "__main__":
    unittest.main()
