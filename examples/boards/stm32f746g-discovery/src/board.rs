//! Pins, clocks and faults of the STM32F746G-DISCO.

extern crate alloc;

use alloc::{boxed::Box, vec};
use core::fmt::{self, Write};

use drivers_stmicroelectronics::{memory::MemoryManager, memory_protection, n25q128a};
use embassy_stm32::{
    Config, Peri, bind_interrupts,
    mode::Blocking,
    pac, peripherals,
    qspi::Qspi,
    rcc,
    time::Hertz,
    usart::{self, BufferedUart},
};

bind_interrupts!(struct Interrupts {
    USART1 => usart::BufferedInterruptHandler<peripherals::USART1>;
});

/// The peripherals that the system uses.
pub struct Board {
    /// The virtual serial port of the ST-LINK, 115,200 baud.
    pub console: BufferedUart<'static>,
    /// The bus of the 16 MiB serial flash.
    pub flash: Qspi<'static, peripherals::QUADSPI, Blocking>,
    pub random: Peri<'static, peripherals::RNG>,
    #[cfg(feature = "watchdog")]
    pub watchdog: Peri<'static, peripherals::IWDG>,
}

/// The core at 216 MHz from the 25 MHz crystal, and 48 MHz for the random
/// number generator.
fn clocks() -> Config {
    let mut configuration = Config::default();
    configuration.rcc.hse = Some(rcc::Hse {
        freq: Hertz(25_000_000),
        mode: rcc::HseMode::Oscillator,
    });
    configuration.rcc.pll_src = rcc::PllSource::HSE;
    configuration.rcc.pll = Some(rcc::Pll {
        prediv: rcc::PllPreDiv::DIV25,
        mul: rcc::PllMul::MUL432,
        divp: Some(rcc::PllPDiv::DIV2),
        divq: Some(rcc::PllQDiv::DIV9),
        divr: None,
    });
    configuration.rcc.sys = rcc::Sysclk::PLL1_P;
    configuration.rcc.ahb_pre = rcc::AHBPrescaler::DIV1;
    configuration.rcc.apb1_pre = rcc::APBPrescaler::DIV4;
    configuration.rcc.apb2_pre = rcc::APBPrescaler::DIV2;
    configuration.rcc.mux.clk48sel = rcc::mux::Clk48sel::PLL1_Q;
    configuration
}

/// Starts the clocks, the heap and the peripherals.
///
/// Call once, before the first allocation.
pub fn initialize(memory: &MemoryManager) -> Board {
    let (start, size) = heap_region();
    // SAFETY: the linker reserves this RAM for the heap, and nothing has
    // allocated yet.
    unsafe { drivers_stmicroelectronics::memory::initialize_internal_region(memory, start, size) };

    let p = embassy_stm32::init(clocks());
    memory_protection::initialize(
        #[cfg(feature = "sdram")]
        sdram::SIZE_BITS,
    );

    #[cfg(feature = "sdram")]
    {
        let start = sdram::initialize(sdram::Pins {
            fmc: p.FMC,
            a0: p.PF0,
            a1: p.PF1,
            a2: p.PF2,
            a3: p.PF3,
            a4: p.PF4,
            a5: p.PF5,
            a6: p.PF12,
            a7: p.PF13,
            a8: p.PF14,
            a9: p.PF15,
            a10: p.PG0,
            a11: p.PG1,
            ba0: p.PG4,
            ba1: p.PG5,
            d0: p.PD14,
            d1: p.PD15,
            d2: p.PD0,
            d3: p.PD1,
            d4: p.PE7,
            d5: p.PE8,
            d6: p.PE9,
            d7: p.PE10,
            d8: p.PE11,
            d9: p.PE12,
            d10: p.PE13,
            d11: p.PE14,
            d12: p.PE15,
            d13: p.PD8,
            d14: p.PD9,
            d15: p.PD10,
            nbl0: p.PE0,
            nbl1: p.PE1,
            sdcke: p.PC3,
            sdclk: p.PG8,
            sdncas: p.PG15,
            sdne: p.PH3,
            sdnras: p.PF11,
            sdnwe: p.PH5,
        });
        // SAFETY: the controller is initialized, and only the heap uses the
        // SDRAM.
        unsafe {
            drivers_stmicroelectronics::memory::initialize_external_region(
                memory,
                start,
                1 << sdram::SIZE_BITS,
            )
        };
    }

    let mut configuration = usart::Config::default();
    configuration.baudrate = 115_200;
    // Wake the reader at each byte: a person types at the console.
    configuration.eager_reads = Some(1);
    let console = BufferedUart::new(
        p.USART1,
        p.PB7,
        p.PA9,
        Box::leak(vec![0; 32].into_boxed_slice()),
        Box::leak(vec![0; 128].into_boxed_slice()),
        Interrupts,
        configuration,
    )
    .expect("Invalid console configuration");

    // 216 MHz divided by 3: 72 MHz.
    let flash = Qspi::new_blocking_bank1(
        p.QUADSPI,
        p.PD11,
        p.PD12,
        p.PE2,
        p.PD13,
        p.PB2,
        p.PB6,
        n25q128a::configuration(2),
    );

    Board {
        console,
        flash,
        random: p.RNG,
        #[cfg(feature = "watchdog")]
        watchdog: p.IWDG,
    }
}

/// The RAM between the static data and the stack.
fn heap_region() -> (*mut u8, usize) {
    unsafe extern "C" {
        static mut __sheap: u8;
        static _heap_end: u8;
    }
    let start = &raw mut __sheap;
    (start, (&raw const _heap_end) as usize - start as usize)
}

/// The 8 MiB SDRAM: an IS42S32400F with 16 of its 32 data lines connected.
#[cfg(feature = "sdram")]
mod sdram {
    use embassy_stm32::{Peri, fmc::Fmc, peripherals::*};
    use stm32_fmc::{SdramChip, SdramConfiguration, SdramTiming};

    /// Base 2 logarithm of the usable size.
    pub const SIZE_BITS: u32 = 23;

    struct Is42s32400fOn16Bits;

    impl SdramChip for Is42s32400fOn16Bits {
        /// Burst of one, sequential, CAS latency 3, single write burst.
        const MODE_REGISTER: u16 = 0x0230;

        const CONFIG: SdramConfiguration = SdramConfiguration {
            column_bits: 8,
            row_bits: 12,
            memory_data_width: 16,
            internal_banks: 4,
            cas_latency: 3,
            write_protection: false,
            read_burst: true,
            read_pipe_delay_cycles: 0,
        };

        /// Speed grade 6. The clock is half of the 216 MHz bus clock, and the
        /// delays are in cycles of that clock.
        const TIMING: SdramTiming = SdramTiming {
            startup_delay_ns: 100_000,
            max_sd_clock_hz: 108_000_000,
            // 4,096 rows in 64 ms.
            refresh_period_ns: 15_625,
            mode_register_to_active: 2,
            exit_self_refresh: 8,
            active_to_precharge: 5,
            row_cycle: 7,
            row_precharge: 2,
            row_to_column: 2,
        };
    }

    pub struct Pins {
        pub fmc: Peri<'static, FMC>,
        pub a0: Peri<'static, PF0>,
        pub a1: Peri<'static, PF1>,
        pub a2: Peri<'static, PF2>,
        pub a3: Peri<'static, PF3>,
        pub a4: Peri<'static, PF4>,
        pub a5: Peri<'static, PF5>,
        pub a6: Peri<'static, PF12>,
        pub a7: Peri<'static, PF13>,
        pub a8: Peri<'static, PF14>,
        pub a9: Peri<'static, PF15>,
        pub a10: Peri<'static, PG0>,
        pub a11: Peri<'static, PG1>,
        pub ba0: Peri<'static, PG4>,
        pub ba1: Peri<'static, PG5>,
        pub d0: Peri<'static, PD14>,
        pub d1: Peri<'static, PD15>,
        pub d2: Peri<'static, PD0>,
        pub d3: Peri<'static, PD1>,
        pub d4: Peri<'static, PE7>,
        pub d5: Peri<'static, PE8>,
        pub d6: Peri<'static, PE9>,
        pub d7: Peri<'static, PE10>,
        pub d8: Peri<'static, PE11>,
        pub d9: Peri<'static, PE12>,
        pub d10: Peri<'static, PE13>,
        pub d11: Peri<'static, PE14>,
        pub d12: Peri<'static, PE15>,
        pub d13: Peri<'static, PD8>,
        pub d14: Peri<'static, PD9>,
        pub d15: Peri<'static, PD10>,
        pub nbl0: Peri<'static, PE0>,
        pub nbl1: Peri<'static, PE1>,
        pub sdcke: Peri<'static, PC3>,
        pub sdclk: Peri<'static, PG8>,
        pub sdncas: Peri<'static, PG15>,
        pub sdne: Peri<'static, PH3>,
        pub sdnras: Peri<'static, PF11>,
        pub sdnwe: Peri<'static, PH5>,
    }

    /// Starts the SDRAM and returns its address.
    pub fn initialize(p: Pins) -> *mut u8 {
        let mut sdram = Fmc::sdram_a12bits_d16bits_4banks_bank1(
            p.fmc,
            p.a0,
            p.a1,
            p.a2,
            p.a3,
            p.a4,
            p.a5,
            p.a6,
            p.a7,
            p.a8,
            p.a9,
            p.a10,
            p.a11,
            p.ba0,
            p.ba1,
            p.d0,
            p.d1,
            p.d2,
            p.d3,
            p.d4,
            p.d5,
            p.d6,
            p.d7,
            p.d8,
            p.d9,
            p.d10,
            p.d11,
            p.d12,
            p.d13,
            p.d14,
            p.d15,
            p.nbl0,
            p.nbl1,
            p.sdcke,
            p.sdclk,
            p.sdncas,
            p.sdne,
            p.sdnras,
            p.sdnwe,
            Is42s32400fOn16Bits,
        );
        sdram.init(&mut embassy_time::Delay).cast()
    }
}

/// Writes to the console without its driver: a fault can happen anywhere.
struct FaultConsole;

impl Write for FaultConsole {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            // Bounded: a port that is not started never empties.
            for _ in 0..100_000 {
                if pac::USART1.isr().read().txe() {
                    break;
                }
            }
            pac::USART1
                .tdr()
                .write(|register| register.set_dr(byte.into()));
        }
        Ok(())
    }
}

/// Prints the message on the console, then resets the microcontroller.
fn fault(message: fmt::Arguments) -> ! {
    cortex_m::interrupt::disable();
    let _ = write!(FaultConsole, "\r\n{message}\r\n");
    for _ in 0..100_000 {
        if pac::USART1.isr().read().tc() {
            break;
        }
    }
    cortex_m::peripheral::SCB::sys_reset()
}

#[panic_handler]
fn panic(information: &core::panic::PanicInfo) -> ! {
    fault(format_args!("Xila panic: {information}"))
}

#[cortex_m_rt::exception]
unsafe fn HardFault(frame: &cortex_m_rt::ExceptionFrame) -> ! {
    fault(format_args!(
        "Xila panic: hard fault at {:#010x} (called from {:#010x})",
        frame.pc(),
        frame.lr()
    ))
}

#[cortex_m_rt::exception]
unsafe fn DefaultHandler(interrupt: i16) -> ! {
    fault(format_args!("Xila panic: unhandled interrupt {interrupt}"))
}
