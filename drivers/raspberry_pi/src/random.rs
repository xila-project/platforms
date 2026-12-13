//! The true random number generator (TRNG) of the RP2350 as a character
//! device.
//!
//! The TRNG samples a ring oscillator. Its health checks stay on:
//! autocorrelation, CRNGT and the von Neumann balancer. When a check fails,
//! the TRNG stops. The driver then resets the TRNG and generates the block
//! again, at most [`RESTARTS`] times in one read. A read also fails when a
//! block takes more than [`ATTEMPTS`] reads of the status. A failed read
//! returns an error and gives no bytes.
//!
//! The blocking driver of `embassy-rp` is not used: it panics on a CRNGT or
//! von Neumann error, and it waits for a block without a limit.

use core::cmp::min;
use core::task::Poll;
use embassy_rp::Peri;
use embassy_rp::pac;
use embassy_rp::peripherals::TRNG;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use file_system::{
    DirectBaseOperations, DirectCharacterDevice, MountOperations, Size, mount::MutexMountWrapper,
};
use io_error::{Kind, Result};

/// Bytes of one block of the TRNG (192 bits).
const BLOCK_SIZE: usize = 24;

/// Reads of the busy flag before the wait for one block fails. With these
/// settings, a block takes about 2 ms (RP2350 datasheet, section 12.12.2). At
/// 150 MHz, this limit is about 50 times longer.
const ATTEMPTS: u32 = 1_000_000;

/// Resets of the TRNG in one read before the read fails.
const RESTARTS: u32 = 4;

/// Clock cycles between two samples of the ring oscillator. The datasheet
/// recommends 20 to 25 with an inverter chain length of 0 or 1.
const SAMPLE_COUNT: u32 = 25;

/// Inverter chain length of the ring oscillator.
const INVERTER_CHAIN_LENGTH: u8 = 1;

fn configure() {
    let trng = pac::TRNG;
    // The driver reads the status, so every interrupt of the TRNG stays masked.
    trng.rng_imr().write(|register| {
        register.set_ehr_valid_int_mask(true);
        register.set_autocorr_err_int_mask(true);
        register.set_crngt_err_int_mask(true);
        register.set_vn_err_int_mask(true);
    });
    trng.trng_config()
        .write(|register| register.set_rnd_src_sel(INVERTER_CHAIN_LENGTH));
    trng.sample_cnt1().write_value(SAMPLE_COUNT);
    // All bypass bits off: every health check is on.
    trng.trng_debug_control().write(|_| {});
}

/// Resets the TRNG after a failed health check or a timeout. The reset also
/// clears the configuration.
fn reset() {
    let trng = pac::TRNG;
    trng.trng_sw_reset()
        .write(|register| register.set_trng_sw_reset(true));
    // The TRNG needs a delay after the reset. One read of the register is
    // enough, as in `embassy-rp`.
    let _ = trng.trng_sw_reset().read();
    configure();
}

fn start() {
    pac::TRNG
        .rnd_source_enable()
        .write(|register| register.set_rnd_src_en(true));
}

fn stop() {
    let trng = pac::TRNG;
    trng.rnd_source_enable()
        .write(|register| register.set_rnd_src_en(false));
    trng.rst_bits_counter()
        .write(|register| register.set_rst_bits_counter(true));
}

/// Waits for a block. Returns `false` when a health check failed or when the
/// block took too long.
fn wait_for_block() -> bool {
    let trng = pac::TRNG;
    for _ in 0..ATTEMPTS {
        if !trng.trng_busy().read().trng_busy() {
            return trng.trng_valid().read().ehr_valid();
        }
    }
    false
}

/// Reads the six registers of a block. The read of the last register starts
/// the next block, so a block is always read whole and never given twice.
fn read_block() -> [u8; BLOCK_SIZE] {
    let trng = pac::TRNG;
    let registers = [
        trng.ehr_data0(),
        trng.ehr_data1(),
        trng.ehr_data2(),
        trng.ehr_data3(),
        trng.ehr_data4(),
        trng.ehr_data5(),
    ];
    let mut block = [0; BLOCK_SIZE];
    for (bytes, register) in block.chunks_exact_mut(4).zip(registers) {
        bytes.copy_from_slice(&register.read().to_ne_bytes());
    }
    block
}

fn fill(buffer: &mut [u8]) -> Result<()> {
    let mut restarts = 0;
    start();
    for chunk in buffer.chunks_mut(BLOCK_SIZE) {
        while !wait_for_block() {
            reset();
            restarts += 1;
            if restarts > RESTARTS {
                return Err(Kind::InputOutput);
            }
            start();
        }
        chunk.copy_from_slice(&read_block()[..chunk.len()]);
    }
    stop();
    Ok(())
}

/// Hardware random number generator character device of the RP2350.
pub struct RandomDevice {
    inner: MutexMountWrapper<CriticalSectionRawMutex, Peri<'static, TRNG>>,
}

impl RandomDevice {
    /// Maximum bytes generated in one read: two blocks of the TRNG. A read
    /// blocks the executor while the TRNG works, about 4 ms.
    pub const MAX_BATCH_SIZE: usize = 2 * BLOCK_SIZE;

    /// Create a new `RandomDevice` from the TRNG peripheral.
    pub fn new(peripheral: Peri<'static, TRNG>) -> Self {
        configure();
        Self {
            inner: MutexMountWrapper::new_mounted(peripheral),
        }
    }
}

impl DirectBaseOperations for RandomDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| {
            if buffer.is_empty() {
                return Ok(0);
            }
            // The guard gives one reader at a time the peripheral.
            let _peripheral = self.inner.try_get()?;
            let to_read = min(buffer.len(), Self::MAX_BATCH_SIZE);
            fill(&mut buffer[..to_read])?;
            Ok(to_read)
        })
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        _buffer: &[u8],
        _position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn set_position(&self, _position: Size, _new_position: &file_system::Position) -> Result<Size> {
        Err(Kind::Unsupported)
    }
}

impl MountOperations for RandomDevice {
    fn unmount(&self) -> Result<()> {
        self.inner.unmount()
    }
}

impl DirectCharacterDevice for RandomDevice {}
