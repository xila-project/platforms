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

    let peripherals = embassy_stm32::init(clocks());
    memory_protection::initialize(
        #[cfg(feature = "sdram")]
        sdram::SIZE_BITS,
    );
    // A stack overflow causes a memory management fault, or a hard fault when
    // interrupts are masked. The processor enters the handler without the
    // exception frame, and records the failed stacking (MSTKERR in CFSR).
    // SAFETY: the start of the firmware owns the core peripherals.
    unsafe { cortex_m::Peripherals::steal() }
        .SCB
        .enable(cortex_m::peripheral::scb::Exception::MemoryManagement);

    #[cfg(feature = "sdram")]
    {
        let start = sdram::initialize(sdram::Pins {
            fmc: peripherals.FMC,
            a0: peripherals.PF0,
            a1: peripherals.PF1,
            a2: peripherals.PF2,
            a3: peripherals.PF3,
            a4: peripherals.PF4,
            a5: peripherals.PF5,
            a6: peripherals.PF12,
            a7: peripherals.PF13,
            a8: peripherals.PF14,
            a9: peripherals.PF15,
            a10: peripherals.PG0,
            a11: peripherals.PG1,
            ba0: peripherals.PG4,
            ba1: peripherals.PG5,
            d0: peripherals.PD14,
            d1: peripherals.PD15,
            d2: peripherals.PD0,
            d3: peripherals.PD1,
            d4: peripherals.PE7,
            d5: peripherals.PE8,
            d6: peripherals.PE9,
            d7: peripherals.PE10,
            d8: peripherals.PE11,
            d9: peripherals.PE12,
            d10: peripherals.PE13,
            d11: peripherals.PE14,
            d12: peripherals.PE15,
            d13: peripherals.PD8,
            d14: peripherals.PD9,
            d15: peripherals.PD10,
            nbl0: peripherals.PE0,
            nbl1: peripherals.PE1,
            sdcke: peripherals.PC3,
            sdclk: peripherals.PG8,
            sdncas: peripherals.PG15,
            sdne: peripherals.PH3,
            sdnras: peripherals.PF11,
            sdnwe: peripherals.PH5,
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
        peripherals.USART1,
        peripherals.PB7,
        peripherals.PA9,
        Box::leak(vec![0; 32].into_boxed_slice()),
        Box::leak(vec![0; 128].into_boxed_slice()),
        Interrupts,
        configuration,
    )
    .expect("Invalid console configuration");

    // 216 MHz divided by 3: 72 MHz.
    let flash = Qspi::new_blocking_bank1(
        peripherals.QUADSPI,
        peripherals.PD11,
        peripherals.PD12,
        peripherals.PE2,
        peripherals.PD13,
        peripherals.PB2,
        peripherals.PB6,
        n25q128a::configuration(2),
    );

    Board {
        console,
        flash,
        random: peripherals.RNG,
        #[cfg(feature = "watchdog")]
        watchdog: peripherals.IWDG,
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

        /// Speed grade 6. The FMC allows at most 100 MHz for the SDRAM clock
        /// (STM32F746 datasheet), so the clock is a third of the 216 MHz bus
        /// clock. The delays are in cycles of the SDRAM clock.
        const TIMING: SdramTiming = SdramTiming {
            startup_delay_ns: 100_000,
            max_sd_clock_hz: 100_000_000,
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
    pub fn initialize(peripherals: Pins) -> *mut u8 {
        let mut sdram = Fmc::sdram_a12bits_d16bits_4banks_bank1(
            peripherals.fmc,
            peripherals.a0,
            peripherals.a1,
            peripherals.a2,
            peripherals.a3,
            peripherals.a4,
            peripherals.a5,
            peripherals.a6,
            peripherals.a7,
            peripherals.a8,
            peripherals.a9,
            peripherals.a10,
            peripherals.a11,
            peripherals.ba0,
            peripherals.ba1,
            peripherals.d0,
            peripherals.d1,
            peripherals.d2,
            peripherals.d3,
            peripherals.d4,
            peripherals.d5,
            peripherals.d6,
            peripherals.d7,
            peripherals.d8,
            peripherals.d9,
            peripherals.d10,
            peripherals.d11,
            peripherals.d12,
            peripherals.d13,
            peripherals.d14,
            peripherals.d15,
            peripherals.nbl0,
            peripherals.nbl1,
            peripherals.sdcke,
            peripherals.sdclk,
            peripherals.sdncas,
            peripherals.sdne,
            peripherals.sdnras,
            peripherals.sdnwe,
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

/// Overflows the main stack, to check that the overflow faults at the guard.
#[cfg(feature = "test-stack-overflow")]
#[inline(never)]
pub fn overflow_stack(depth: u32) -> u32 {
    let mut frame = [0_u8; 256];
    frame[0] = depth as u8;
    core::hint::black_box(&mut frame);
    if core::hint::black_box(depth) == u32::MAX {
        return 0;
    }
    overflow_stack(depth + 1).wrapping_add(u32::from(frame[1]))
}

#[panic_handler]
fn panic(information: &core::panic::PanicInfo) -> ! {
    fault(format_args!("Xila panic: {information}"))
}

/// MMARVALID of the configurable fault status register: MMFAR holds the
/// address of the memory management fault.
const MEMORY_FAULT_ADDRESS_VALID: u32 = 1 << 7;

/// Bytes of main stack that the fault report needs.
const FAULT_STACK_SIZE: usize = 2048;

// Entry of the hard fault and memory management fault handlers.
//
// The processor stacks the exception frame on the active stack. After a stack
// overflow, the stack pointer is in the guard region below the SRAM, and the
// frame is missing. The handler cannot push there, so it moves the stack
// pointer to the top of the main stack before its first push. It does the same
// when the stack pointer is outside the main stack, for example in a coroutine
// stack, or when less than `FAULT_STACK_SIZE` bytes of the main stack are free.
// In these cases, the frame is far from the top of the main stack, so the
// report does not overwrite it. The system resets after the report, so the
// overwritten stack does not matter.
//
// The entry reads only the main stack pointer. The firmware never selects the
// process stack pointer (CONTROL.SPSEL stays 0), so all thread code, including
// the coroutines, runs on the main stack pointer.
core::arch::global_asm!(
    ".section .text.fault_entry, \"ax\", %progbits",
    ".global HardFault",
    ".global MemoryManagement",
    ".type HardFault, %function",
    ".thumb_func",
    "HardFault:",
    "    mrs r0, msp",
    "    ldr r1, =_stack_start",
    "    cmp r0, r1",
    "    bhi 1f",
    "    ldr r2, =_stack_end + {size}",
    "    cmp r0, r2",
    "    bhs 2f",
    "1:",
    "    msr msp, r1",
    "2:",
    "    b {report}",
    ".size HardFault, . - HardFault",
    ".thumb_set MemoryManagement, HardFault",
    size = const FAULT_STACK_SIZE,
    report = sym report_fault,
);

unsafe extern "C" {
    /// Bottom of the main stack.
    static _stack_end: u8;
}

/// Reports a hard fault or a memory management fault. `stack_pointer` is the
/// main stack pointer at the entry of the handler.
unsafe extern "C" fn report_fault(stack_pointer: usize) -> ! {
    let name = match cortex_m::peripheral::SCB::vect_active() {
        cortex_m::peripheral::scb::VectActive::Exception(
            cortex_m::peripheral::scb::Exception::MemoryManagement,
        ) => "memory management fault",
        _ => "hard fault",
    };
    // SAFETY: the fault handler only reads the fault status registers.
    let control = unsafe { &*cortex_m::peripheral::SCB::PTR };
    // The address of the failed access, if the processor recorded it. It did
    // not when only the stacking of an exception frame failed.
    let address = (control.cfsr.read() & MEMORY_FAULT_ADDRESS_VALID != 0)
        .then(|| control.mmfar.read() as usize);
    // A push can fault in the guard while the exception frame still fits above
    // it. The stack pointer then stays in the main stack.
    let end = (&raw const _stack_end) as usize;
    let guard = end - memory_protection::STACK_GUARD_SIZE..end;
    if stack_pointer < end || address.is_some_and(|address| guard.contains(&address)) {
        match address {
            Some(address) => fault(format_args!(
                "Xila panic: {name}: main stack overflow (access at {address:#010x})"
            )),
            None => fault(format_args!(
                "Xila panic: {name}: main stack overflow (access address unknown)"
            )),
        }
    }
    // SAFETY: the stack pointer is in the main stack or in a coroutine stack in
    // the heap, and the processor stacked the frame there.
    let frame = unsafe { &*(stack_pointer as *const cortex_m_rt::ExceptionFrame) };
    fault(format_args!(
        "Xila panic: {name} at {:#010x} (called from {:#010x})",
        frame.pc(),
        frame.lr()
    ))
}

#[cortex_m_rt::exception]
unsafe fn DefaultHandler(interrupt: i16) -> ! {
    fault(format_args!("Xila panic: unhandled interrupt {interrupt}"))
}
