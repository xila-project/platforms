//! I2S sample stream over the esp-hal I2S transmitter with DMA (ESP32-S3).
//!
//! [`EspI2s`] implements `peripherals::i2s::I2sController` for one I2S
//! transmitter in the controller role. The firmware mounts it at
//! `/devices/i2s/<name>` with `drivers_peripherals::DeviceClass::mount`. Receive
//! and the target role are not supported: esp-hal 1.3 has no I2S target driver,
//! and receive is follow-up work (platforms#521).
//!
//! The transmit buffer is a circular ring of eight DMA descriptors in
//! internal memory (`ring.rs`). The driver reserves it at start and frees it
//! at stop. A write copies the samples of the caller straight into the ring.
//! The DMA takes the ring one descriptor at a time, so samples of a partly
//! filled descriptor wait for the next write. The DMA starts when half the
//! ring is full. It stops at the first descriptor that the CPU has not filled
//! again, and the driver counts one underrun. The samples that the DMA did not
//! send stay in place, and the DMA starts again at the oldest of them: at once
//! when the CPU had filled them before the stop, otherwise when half the ring
//! is full.
//!
//! The configuration must give an exact bit clock: the frame (slot bits times
//! slots, with two slots for one channel) must divide 256 bits and be at most
//! 64 bits. Other configurations return `Unsupported`. 24-bit samples need
//! 32-bit slots.
//!
//! A started stream holds the audio sleep lock until its stop, so the system
//! does not enter light sleep, also while the stream has no samples to send.
//!
//! The driver uses no DMA interrupt, so the transmitter stays in blocking mode
//! and runs on any executor. While the DMA runs or a writer waits for space, a
//! task checks the ring once for each descriptor period and signals readiness.
//! The task also finds a stopped transmitter and starts the DMA again, so that
//! samples queued by the last write are sent without another call. This depends on the `TX_IDLE` status bit, which
//! the transmitter sets when its FIFO runs empty (`TX_STOP_EN`).

use alloc::boxed::Box;
use core::{
    cell::RefCell,
    mem,
    sync::atomic::{AtomicBool, Ordering},
};

use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer};
use esp_hal::{
    Blocking,
    i2s::master::{
        Channels, ConfigError, DataFormat, I2sTx, I2sTxDmaTransfer, TdmConfig, UnitConfig,
    },
    peripherals::{I2S0, I2S1},
    time::Rate,
};
use io_error::Kind;
pub use peripherals::i2s::Configuration;
use peripherals::i2s::{BUSY, Capabilities, Directions, I2sController, Role, Standard, Status};
use task::{
    Manager, TaskIdentifier,
    power::{LockClass, SleepLock},
};

#[cfg(feature = "i2s-diagnostics")]
pub mod diagnostics;
mod logic;
mod ring;

use logic::{
    DESCRIPTORS, Descriptors, MAXIMUM_CHANNELS, bit_clock_divider, free_bytes,
    is_valid_buffer_size, resumes_after_stop, start_descriptor, write, write_result,
};
use ring::{Ring, RingStart};

/// The board transmitter or the error returned when configuring it.
pub type Transmitter = core::result::Result<I2sTx<'static, Blocking>, ConfigError>;
type Transfer = I2sTxDmaTransfer<'static, Blocking, RingStart>;

/// The most reads of `TX_UPDATE` before a start gives up: about 1 ms at
/// 240 MHz. The copy takes a few cycles of the I2S module clock, which runs
/// at 2 MHz or more.
const UPDATE_READS: u32 = 10_000;

/// The I2S peripheral that drives the transmitter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port {
    I2s0,
    I2s1,
}

impl Port {
    /// Copies the transmitter configuration to the I2S clock domain.
    ///
    /// esp-hal 1.3 sets `TX_UPDATE` only when it creates the driver, so a
    /// configuration applied later does not reach the transmitter. ESP-IDF
    /// sets it before each start, as the ESP32-S3 technical reference manual
    /// requires (platforms#522).
    ///
    /// Like ESP-IDF, it first resets the transmitter and its FIFO, so that a
    /// stop in the middle of a frame does not hold the update. The hardware
    /// clears `TX_UPDATE` when the copy is done. The caller holds the state
    /// lock, which masks interrupts, so the wait is bounded: it returns false
    /// when the bit is still set after `UPDATE_READS` reads.
    fn update_transmitter(self) -> bool {
        macro_rules! update {
            ($registers:expr) => {{
                let registers = $registers;
                registers.tx_conf().modify(|_, writer| {
                    writer.tx_reset().set_bit();
                    writer.tx_fifo_reset().set_bit()
                });
                registers
                    .tx_conf()
                    .modify(|_, writer| writer.tx_update().set_bit());
                (0..UPDATE_READS).any(|_| registers.tx_conf().read().tx_update().bit_is_clear())
            }};
        }
        match self {
            Self::I2s0 => update!(I2S0::regs()),
            Self::I2s1 => update!(I2S1::regs()),
        }
    }
}

enum Transmit {
    Stopped(I2sTx<'static, Blocking>),
    /// Started, with the DMA idle until `START_DESCRIPTORS` descriptors are
    /// full.
    Idle(I2sTx<'static, Blocking>),
    Running(Transfer),
    /// Left only by a failed transition.
    Failed,
}

struct State {
    port: Port,
    buffer_bytes: usize,
    configuration: Configuration,
    transmit: Transmit,
    /// Declared after `transmit`: a transfer uses the ring.
    ring: Option<Ring>,
    underruns: u32,
    /// The time the DMA takes to send one descriptor.
    period: Duration,
    /// When the DMA last started.
    started: Instant,
    /// The write position of the CPU in the ring, in bytes.
    position: usize,
    /// Set when the DMA stopped before full descriptors (`can_start`).
    resume: bool,
    callback: Option<fn()>,
    /// Held from start to stop: light sleep stops the I2S clock and the DMA,
    /// also between two starts of the DMA after an underrun.
    sleep_lock: Option<SleepLock>,
}

impl State {
    fn descriptor_bytes(&self) -> usize {
        self.buffer_bytes / DESCRIPTORS
    }

    /// Starts the DMA at the oldest full descriptor when the ring holds
    /// `START_DESCRIPTORS` of them.
    fn start_transfer(&mut self) -> Result<(), Kind> {
        let (Transmit::Idle(_), Some(ring)) = (&self.transmit, &self.ring) else {
            return Ok(());
        };
        let Some(first) =
            start_descriptor(ring, self.position, self.descriptor_bytes(), self.resume)
        else {
            return Ok(());
        };
        // The samples stay in the ring. The next write tries again.
        if !self.port.update_transmitter() {
            #[cfg(feature = "i2s-diagnostics")]
            diagnostics::count(&diagnostics::START_FAILURES, 1);
            return Err(Kind::InputOutput);
        }
        let buffer = ring.transfer_from(first);
        let Transmit::Idle(transmitter) = mem::replace(&mut self.transmit, Transmit::Failed) else {
            return Ok(());
        };
        match transmitter.write(buffer) {
            Ok(transfer) => {
                #[cfg(feature = "i2s-diagnostics")]
                diagnostics::count(&diagnostics::STARTS, 1);
                self.resume = false;
                self.transmit = Transmit::Running(transfer);
                self.started = Instant::now();
                Ok(())
            }
            Err((_, transmitter, _)) => {
                #[cfg(feature = "i2s-diagnostics")]
                diagnostics::count(&diagnostics::START_FAILURES, 1);
                self.transmit = Transmit::Idle(transmitter);
                Err(Kind::InputOutput)
            }
        }
    }

    /// Counts an underrun when the transmitter has stopped. The descriptors
    /// that the CPU filled stay owned by the DMA for `start_transfer`.
    fn check_underrun(&mut self) {
        // Without the ring, a write is in progress and checks again after it.
        let (Transmit::Running(transfer), Some(_)) = (&self.transmit, &self.ring) else {
            return;
        };
        // The transmitter can read as idle just after the start, before its
        // FIFO fills, but cannot run out within one descriptor period.
        if Instant::now() < self.started + self.period || !transfer.is_done() {
            return;
        }
        #[cfg(feature = "i2s-diagnostics")]
        diagnostics::check_idle(|| transfer.is_done());
        let Transmit::Running(transfer) = mem::replace(&mut self.transmit, Transmit::Failed) else {
            return;
        };
        self.transmit = Transmit::Idle(transfer.stop().0);
        self.underruns = self.underruns.saturating_add(1);
        if let Some(ring) = &self.ring {
            #[cfg(feature = "i2s-diagnostics")]
            diagnostics::stop(ring.dma_owned(), self.position, self.descriptor_bytes());
            self.resume = resumes_after_stop(ring, self.position, self.descriptor_bytes());
        }
    }

    /// The free bytes of the ring. A writer that waits for readiness calls
    /// only this function, so it also tries again a start that failed after
    /// an underrun. Otherwise a full ring would stay stopped until `STOP`.
    fn writable(&mut self) -> usize {
        self.check_underrun();
        let _ = self.start_transfer();
        match (&self.transmit, &self.ring) {
            (Transmit::Idle(_) | Transmit::Running(_), Some(ring)) => {
                free_bytes(ring.dma_owned(), self.position, self.descriptor_bytes())
            }
            _ => 0,
        }
    }

    fn running(&self) -> bool {
        matches!(self.transmit, Transmit::Idle(_) | Transmit::Running(_))
    }

    /// Takes the ring for a write, with the write position and the size of
    /// one descriptor.
    fn take_ring(&mut self) -> Result<(Ring, usize, usize), Kind> {
        // Retry a start that failed after an underrun, also with a full ring.
        self.check_underrun();
        self.start_transfer()?;
        if !self.running() {
            return Err(Kind::InvalidState);
        }
        let ring = self.ring.take().ok_or(Kind::InvalidState)?;
        Ok((ring, self.position, self.descriptor_bytes()))
    }

    /// Gives back the ring of `take_ring` after a write of `total` bytes, and
    /// starts the DMA if it can.
    fn return_ring(&mut self, ring: Ring, position: usize, total: usize) -> Result<usize, Kind> {
        self.ring = Some(ring);
        self.position = position;
        // The DMA can run out while the write copies.
        self.check_underrun();
        let start = self.start_transfer();
        write_result(total, start)
    }

    /// Starts the stream with `ring`, which the caller reserved outside the
    /// critical section.
    fn start(&mut self, ring: Ring) -> Result<(), Kind> {
        let transmitter = match mem::replace(&mut self.transmit, Transmit::Failed) {
            Transmit::Stopped(transmitter) => transmitter,
            other => {
                self.transmit = other;
                return Err(BUSY);
            }
        };
        self.ring = Some(ring);
        self.sleep_lock = Some(SleepLock::acquire(LockClass::Audio));
        self.transmit = Transmit::Idle(transmitter);
        self.underruns = 0;
        self.position = 0;
        self.resume = false;
        let bytes_per_second =
            u64::from(self.configuration.sample_rate) * self.configuration.frame_bytes() as u64;
        self.period = Duration::from_micros(
            (self.descriptor_bytes() as u64 * 1_000_000 / bytes_per_second).max(1),
        );
        Ok(())
    }

    fn stop(&mut self) {
        self.transmit = match mem::replace(&mut self.transmit, Transmit::Failed) {
            Transmit::Running(transfer) => Transmit::Stopped(transfer.stop().0),
            Transmit::Idle(transmitter) | Transmit::Stopped(transmitter) => {
                Transmit::Stopped(transmitter)
            }
            Transmit::Failed => Transmit::Failed,
        };
        self.ring = None;
        self.sleep_lock = None;
    }
}

struct Shared {
    state: Mutex<CriticalSectionRawMutex, RefCell<State>>,
    /// Wakes the task that checks the ring after a write.
    waiting: Signal<CriticalSectionRawMutex, ()>,
    /// Set when a writer finds no space. The task clears it when it notifies
    /// the writer.
    writer: AtomicBool,
}

impl Shared {
    fn with<R>(&self, operation: impl FnOnce(&mut State) -> R) -> R {
        self.state.lock(|state| operation(&mut state.borrow_mut()))
    }

    fn notify(&self) {
        if let Some(callback) = self.with(|state| state.callback) {
            callback();
        }
    }
}

/// Converts a configuration to the esp-hal transmitter configuration.
/// Returns `Unsupported` when the transmitter cannot produce the exact
/// sample rate (see `logic::bit_clock_divider`).
fn unit_configuration(configuration: &Configuration) -> Result<UnitConfig, Kind> {
    if bit_clock_divider(configuration.slot_bits, configuration.channels).is_none() {
        return Err(Kind::Unsupported);
    }
    let data_format = match (configuration.slot_bits, configuration.sample_bits) {
        (32, 32) => DataFormat::Data32Channel32,
        (32, 24) => DataFormat::Data32Channel24,
        (32, 16) => DataFormat::Data32Channel16,
        (32, 8) => DataFormat::Data32Channel8,
        (16, 16) => DataFormat::Data16Channel16,
        (16, 8) => DataFormat::Data16Channel8,
        (8, 8) => DataFormat::Data8Channel8,
        _ => return Err(Kind::Unsupported),
    };
    let channels = match configuration.channels {
        1 => Channels::MONO,
        2 => Channels::STEREO,
        // `bit_clock_divider` limits `count` to `MAXIMUM_CHANNELS`.
        count => Channels::new(count, (1u16 << count) - 1, None),
    };
    let unit = match configuration.standard {
        Standard::Philips => UnitConfig::new_tdm_philips(),
        Standard::LeftJustified => UnitConfig::new_tdm_msb(),
        Standard::PcmShort => UnitConfig::new_tdm_pcm_short(),
        Standard::PcmLong => UnitConfig::new_tdm_pcm_long(),
    };
    Ok(unit
        .with_sample_rate(Rate::from_hz(configuration.sample_rate))
        .with_data_format(data_format)
        .with_channels(channels))
}

/// The esp-hal configuration of `configuration`, for `I2s::new`.
pub fn hardware_configuration(configuration: &Configuration) -> Result<TdmConfig, Kind> {
    let unit = unit_configuration(configuration)?;
    Ok(TdmConfig::new_tdm_philips()
        .with_tx_config(unit)
        .with_rx_config(unit))
}

/// One I2S transmitter.
pub struct EspI2s {
    shared: &'static Shared,
}

impl Drop for EspI2s {
    /// The state outlives the controller, so a running stream would keep its
    /// ring and its sleep lock with no way to stop it.
    fn drop(&mut self) {
        self.shared.with(State::stop);
    }
}

impl I2sController for EspI2s {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            standards: 0b1111,
            roles: 1 << Role::Controller as u8,
            minimum_sample_rate: 8_000,
            maximum_sample_rate: 192_000,
            sample_bits: 0b1111,
            maximum_channels: MAXIMUM_CHANNELS,
            directions: Directions::TRANSMIT,
            transmit_buffer_bytes: self.shared.with(|state| state.buffer_bytes) as u32,
            receive_buffer_bytes: 0,
        }
    }

    fn configuration(&self) -> Configuration {
        self.shared.with(|state| state.configuration)
    }

    fn configure(&mut self, configuration: Configuration) -> Result<(), Kind> {
        self.capabilities().check(&configuration)?;
        let unit = unit_configuration(&configuration)?;
        self.shared.with(|state| {
            let Transmit::Stopped(transmitter) = &mut state.transmit else {
                return Err(BUSY);
            };
            transmitter
                .apply_config(&unit)
                .map_err(|_| Kind::Unsupported)?;
            // Each start updates again and fails when the update fails.
            let _ = state.port.update_transmitter();
            state.configuration = configuration;
            Ok(())
        })
    }

    fn start(&mut self) -> Result<(), Kind> {
        let (stopped, buffer_bytes) = self.shared.with(|state| {
            (
                matches!(state.transmit, Transmit::Stopped(_)),
                state.buffer_bytes,
            )
        });
        if !stopped {
            return Err(BUSY);
        }
        // Allocate outside the critical section, which masks interrupts.
        let ring = Ring::new(buffer_bytes)?;
        self.shared.with(|state| state.start(ring))
    }

    fn stop(&mut self) -> Result<(), Kind> {
        self.shared.with(State::stop);
        self.shared.notify();
        Ok(())
    }

    fn status(&self) -> Status {
        self.shared.with(|state| {
            state.check_underrun();
            // A failed restart keeps the samples. Try it again.
            let _ = state.start_transfer();
            Status {
                running: if state.running() {
                    Directions::TRANSMIT
                } else {
                    Directions::NONE
                },
                underruns: state.underruns,
                overruns: 0,
            }
        })
    }

    fn writable(&self) -> usize {
        let (writable, frame, running) = self.shared.with(|state| {
            (
                state.writable(),
                state.configuration.frame_bytes(),
                state.running(),
            )
        });
        if running && writable < frame {
            self.shared.writer.store(true, Ordering::Release);
            self.shared.waiting.signal(());
        }
        writable
    }

    fn readable(&self) -> usize {
        0
    }

    fn write_with(&mut self, fill: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<usize, Kind> {
        // Copy outside the critical section, which masks interrupts. A ring
        // holds up to 32,640 bytes, and the source can be in PSRAM
        // (platforms#551). `&mut self` excludes a stop or a second write.
        let (mut ring, mut position, descriptor_bytes) = self.shared.with(State::take_ring)?;
        let total = write(&mut ring, &mut position, descriptor_bytes, fill);
        let result = self
            .shared
            .with(|state| state.return_ring(ring, position, total));
        if result == Ok(0) {
            self.shared.writer.store(true, Ordering::Release);
        }
        if result.is_ok() {
            self.shared.waiting.signal(());
        }
        result
    }

    fn read_with(&mut self, _drain: &mut dyn FnMut(&[u8]) -> usize) -> Result<usize, Kind> {
        Err(Kind::InvalidState)
    }

    fn set_readiness_callback(&mut self, callback: fn()) {
        self.shared.with(|state| state.callback = Some(callback));
    }
}

/// After a write, checks the ring once for each descriptor period while the
/// DMA runs or a writer waits. Each check finds a stopped transmitter and
/// starts the DMA again, and notifies a waiting writer when space is free.
async fn signal_space(shared: &'static Shared) {
    loop {
        shared.waiting.wait().await;
        loop {
            let (space, sending, period) = shared.with(|state| {
                let frame = state.configuration.frame_bytes();
                let space = !state.running() || state.writable() >= frame;
                let sending = matches!(state.transmit, Transmit::Running(_));
                (space, sending, state.period)
            });
            if space && shared.writer.swap(false, Ordering::AcqRel) {
                shared.notify();
            }
            if !sending && !shared.writer.load(Ordering::Acquire) {
                break;
            }
            Timer::after(period).await;
        }
    }
}

/// The board description of one I2S node.
pub struct Node {
    /// The node name under `/devices/i2s`.
    pub name: &'static str,
    pub transmitter: Transmitter,
    pub port: Port,
    /// The configuration that the transmitter was built with.
    pub configuration: Configuration,
    /// The transmit ring: a multiple of 192 bytes from 768 to 32,640, so that
    /// each of the eight descriptors holds whole frames of every size.
    pub buffer_bytes: usize,
}

impl EspI2s {
    /// Takes the transmitter of `node` and starts the task that signals free
    /// space. Mount the result with `drivers_peripherals::DeviceClass::mount`.
    pub async fn new(
        node: Node,
        tasks: &'static Manager,
        task: TaskIdentifier,
    ) -> io_error::Result<Self> {
        let buffer_bytes = node.buffer_bytes;
        if !is_valid_buffer_size(buffer_bytes) {
            return Err(io_error::Kind::InvalidArgument);
        }
        let transmitter = node.transmitter.map_err(|error| {
            log::error!("I2S configuration failed: {error:?}");
            io_error::Kind::DeviceUnavailable
        })?;
        let shared: &'static Shared = Box::leak(Box::new(Shared {
            state: Mutex::new(RefCell::new(State {
                port: node.port,
                buffer_bytes,
                configuration: node.configuration,
                transmit: Transmit::Stopped(transmitter),
                ring: None,
                underruns: 0,
                period: Duration::from_millis(1),
                started: Instant::now(),
                position: 0,
                resume: false,
                callback: None,
                sleep_lock: None,
            })),
            waiting: Signal::new(),
            writer: AtomicBool::new(false),
        }));
        tasks
            .spawn(task, "I2S space", None, async move |_| {
                signal_space(shared).await
            })
            .await?;
        Ok(Self { shared })
    }
}
