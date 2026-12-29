#[path = "../src/random/hardware/interval.rs"]
mod interval;

use interval::microseconds;

#[test]
fn an_interval_contains_all_cycles() {
    // The cycles and the frequency of each chip in `hardware.rs`.
    for (cycles, megahertz, expected) in [
        (16, 80, 2),
        (16, 40, 2),
        (1_778, 80, 24),
        (160 * 16, 40, 65),
        (96 * 16, 32, 49),
        (400 * 14, 100, 57),
    ] {
        let interval = microseconds(cycles, megahertz);
        assert_eq!(interval, expected);
        // The timer can report `interval` after `interval - 1` microseconds.
        assert!((interval - 1) * megahertz >= cycles);
    }
}
