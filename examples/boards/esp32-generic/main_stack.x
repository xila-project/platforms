/* The main stack shares the 192 KiB of primary data RAM with the static data and the heap reservation. */
ASSERT(_stack_start - _stack_end >= 40 * 1024, "The ESP32 generic board requires a 40 KiB main stack");
