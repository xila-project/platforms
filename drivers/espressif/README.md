# Espressif peripheral drivers

The `adc` feature exposes one ADC1 input. Plain reads preserve raw codes.
The voltage command uses the available line or curve calibration. The
ESP32-S31 has no voltage scheme. The driver fixes attenuation at construction.

The `random` feature provides hardware entropy on supported chips. The
experimental `seeded-random` feature also provides `RandomDevice::seeded`
on ESP32 and ESP32-S3. Call it once before radio startup. It returns ADC1
after it seeds a software generator. See [decision 0066](../../documentation/decisions/0066-wt32-analog-input.md).

The `pwm` feature uses LEDC on supported chips. The ESP32-P4 uses RMT
channel 0 and a pulse that hardware repeats. It covers 16 Hz to 20 kHz. Duty
is in per mille and the finest step is one tick. RMT can disable an output and
invert its levels. Neither controller latches frequency and duty at a common
period boundary. See [decision 0067](../../documentation/decisions/0067-p4-hardware-pulses.md).
