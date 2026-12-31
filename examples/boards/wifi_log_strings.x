/* The Wi-Fi libraries hold the format strings of their log in `.rodata_wlog_*`.
   The firmware does not enable `print-logs-from-driver` of esp-radio, so no code
   reads them (decision 0124). `INFO` keeps them in the ELF file, but not in the
   image. The code gets addresses near zero, where a read stops the board.

   This script must come before `linkall.x`, which puts the strings in flash. */
SECTIONS
{
  .rodata_wlog 0 (INFO) :
  {
    *(.rodata_wlog_*)
  }

  /* The linker keeps this function of esp-radio only with the log enabled. */
  .wifi_log_function 0 (INFO) :
  {
    *(.literal.__esp_radio_log_writev .text.__esp_radio_log_writev)
  }
}
ASSERT(SIZEOF(.wifi_log_function) == 0, "print-logs-from-driver needs the strings of the driver log: remove wifi_log_strings.x");
