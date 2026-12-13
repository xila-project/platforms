//! Time device for the RP2350. The always-on timer of the chip keeps no time
//! across a power cycle, and the Pico 2 W has no battery: the wall clock
//! starts unsynchronized.

pub use drivers_shared::devices::UnsynchronizedTimeDevice as TimeDevice;
