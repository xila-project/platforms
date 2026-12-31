//! What the product has and runs. [`crate::hardware`] holds the pins, the clocks and the
//! drivers, and the crate `xila-system` the order of the start. `firmware::devices`,
//! `programs`, `services` and `steps` give one part for each feature of `Cargo.toml`.

use firmware::{
    graphics,
    session::{CONSOLE, GRAPHICAL},
    system::{Stage, Step, System},
};

use crate::hardware::{self, Hardware, gpio, screen};

#[esp_hal::main]
fn main() -> ! {
    let (chip, hardware) = hardware::initialize();
    firmware::start(chip, product(hardware))
}

fn product(hardware: Hardware) -> System {
    System::new("WT32-SC01 Plus", hardware.base)
        .devices(firmware::devices(hardware.real_time_clock))
        .devices([
            hardware.pwm,
            #[cfg(feature = "can")]
            hardware.can,
            #[cfg(feature = "one_wire")]
            hardware.one_wire,
            #[cfg(feature = "usb-human-interface")]
            hardware.human_interface,
        ])
        .accounts()
        .graphics(|start| graphics::start(start, hardware.display))
        .network(move |start| firmware::wifi(start, hardware.radio, hardware.random))
        .network_clients(firmware::network_clients())
        .executable_formats(firmware::EXECUTABLE_FORMATS)
        .programs(firmware::programs(&hardware.memory))
        .programs([
            #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
            hardware.wasm_runner.program(),
        ])
        .search_path(firmware::SEARCH_PATH)
        .time_zone()
        .services(firmware::services())
        .steps([
            hardware.sd_card,
            firmware::pins(gpio::controller()),
            firmware::check_random_device(),
            #[cfg(feature = "i2s")]
            hardware.i2s,
            #[cfg(feature = "crash")]
            hardware.crash_report,
            #[cfg(feature = "speaker")]
            hardware.speaker,
            Step::new(Stage::Programs, "screen report", async |_| {
                screen::log_report()
            }),
        ])
        .steps(firmware::steps(hardware.memory, hardware.real_time_clock))
        .startup_file()
        .sessions([CONSOLE, GRAPHICAL])
}
