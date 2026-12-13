//! No battery supplies the real-time clock of the supported boards: the wall
//! clock starts unsynchronized.

pub use drivers_shared::devices::UnsynchronizedTimeDevice as TimeDevice;
