//! I2S sample stream over the esp-hal I2S transmitter with DMA (ESP32-S3).
//!
//! [`EspI2s`] implements `peripherals::i2s::I2sController` for one I2S
//! transmitter in the controller role. The firmware mounts it at
//! `/devices/i2s/<name>` with `drivers_peripherals::i2s::mount_i2s`. Receive and the target role are not supported:
//! esp-hal 1.3 has no I2S target driver, and receive is follow-up work
//! (platforms#521).
//!
//! The transmit buffer is a ring of four DMA descriptors in internal memory.
//! The driver reserves it at start and frees it at stop. A write copies the
//! samples of the caller straight into the ring. The DMA takes the ring one
//! descriptor at a time, so samples of a partly filled descriptor wait for the
//! next write. When the DMA has sent every filled descriptor, the transmitter
//! stops and the driver counts one underrun. The next write starts it again.
//!
//! The driver uses no DMA interrupt, so the transmitter stays in blocking mode
//! and runs on any executor. While a writer waits for space, a task checks the
//! ring once for each descriptor period and signals readiness.

use alloc::boxed::Box;
use core::{alloc::Layout, cell::RefCell, mem, ptr::NonNull};

use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};
use embassy_time::{Duration, Timer};
use esp_hal::{
    Blocking,
    dma::{DmaDescriptor, DmaTxStreamBuf, aligned::DmaAlignedMut},
    i2s::master::{
        Channels, ConfigError, DataFormat, I2sTx, I2sTxDmaTransfer, TdmConfig, UnitConfig,
    },
    peripherals::{I2S0, I2S1},
    time::Rate,
};
use memory::{CapabilityFlags, global_manager};
pub use peripherals::i2s::Configuration;
use peripherals::i2s::{Capabilities, Directions, Error, I2sController, Role, Standard, Status};
use task::{Manager, TaskIdentifier};

/// esp-hal needs at least four descriptors for a stream buffer.
const DESCRIPTORS: usize = 4;
/// The largest descriptor that keeps every descriptor the same size.
const MAXIMUM_DESCRIPTOR_BYTES: usize = 4032;

/// The board transmitter or the error returned when configuring it.
pub type Transmitter = core::result::Result<I2sTx<'static, Blocking>, ConfigError>;
type Transfer = I2sTxDmaTransfer<'static, Blocking, DmaTxStreamBuf>;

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
    fn update_transmitter(self) {
        macro_rules! update {
            ($registers:expr) => {{
                let registers = $registers;
                registers
                    .tx_conf()
                    .modify(|_, writer| writer.tx_update().set_bit());
                while registers.tx_conf().read().tx_update().bit_is_set() {}
            }};
        }
        match self {
            Self::I2s0 => update!(I2S0::regs()),
            Self::I2s1 => update!(I2S1::regs()),
        }
    }
}

/// The samples and the descriptors of the ring, in one allocation of
/// DMA-capable internal memory.
struct Storage {
    pointer: NonNull<u8>,
    layout: Layout,
}

// SAFETY: only the driver state, behind its mutex, accesses the storage.
unsafe impl Send for Storage {}

impl Storage {
    fn new(buffer_bytes: usize) -> Result<Self, Error> {
        let layout = Layout::from_size_align(
            DESCRIPTORS * size_of::<DmaDescriptor>() + buffer_bytes,
            align_of::<DmaDescriptor>().max(4),
        )
        .map_err(|_| Error::InvalidArgument)?;
        let capabilities = CapabilityFlags::DirectMemoryAccess | CapabilityFlags::AlwaysAccessible;
        // SAFETY: the layout has a nonzero size.
        let pointer = unsafe { global_manager().allocate(capabilities, layout) };
        Ok(Self {
            pointer: NonNull::new(pointer).ok_or(Error::OutOfMemory)?,
            layout,
        })
    }

    /// Builds the stream buffer over the storage, filled with silence.
    ///
    /// # Safety
    ///
    /// The caller must drop the buffer, and stop any transfer that uses it,
    /// before it drops the storage, and must not build two buffers at once.
    unsafe fn buffer(&mut self) -> Result<DmaTxStreamBuf, Error> {
        let samples = self.layout.size() - DESCRIPTORS * size_of::<DmaDescriptor>();
        // SAFETY: the allocation holds the descriptors, then the samples. Both
        // are 4-byte aligned and initialized here before use.
        let (descriptors, samples) = unsafe {
            let descriptors = self.pointer.as_ptr().cast::<DmaDescriptor>();
            for index in 0..DESCRIPTORS {
                descriptors.add(index).write(DmaDescriptor::EMPTY);
            }
            let samples_pointer = descriptors.add(DESCRIPTORS).cast::<u8>();
            samples_pointer.write_bytes(0, samples);
            (
                core::slice::from_raw_parts_mut(descriptors, DESCRIPTORS),
                core::slice::from_raw_parts_mut(samples_pointer, samples),
            )
        };
        let descriptors = DmaAlignedMut::new(descriptors).map_err(|_| Error::Other)?;
        let samples = DmaAlignedMut::new(samples).map_err(|_| Error::Other)?;
        DmaTxStreamBuf::new(descriptors, samples).map_err(|_| Error::Other)
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        // SAFETY: the owner stops the DMA and drops the buffer first.
        unsafe { global_manager().deallocate(self.pointer.as_ptr(), self.layout) };
    }
}

enum Transmit {
    Stopped(I2sTx<'static, Blocking>),
    /// Started, with the DMA idle until the next write. The second field
    /// counts the samples already in the buffer.
    Ready(I2sTx<'static, Blocking>, DmaTxStreamBuf, usize),
    Running(Transfer),
    /// Left only by a failed transition.
    Failed,
}

struct State {
    port: Port,
    buffer_bytes: usize,
    configuration: Configuration,
    transmit: Transmit,
    /// Declared after `transmit`: the buffer references the storage.
    storage: Option<Storage>,
    underruns: u32,
    /// The time the DMA takes to send one descriptor.
    period: Duration,
    callback: Option<fn()>,
}

impl State {
    fn descriptor_bytes(&self) -> usize {
        self.buffer_bytes / DESCRIPTORS
    }

    /// The CPU space above which the DMA holds no filled descriptor: the
    /// space then covers the whole ring but a partly filled descriptor.
    fn stopped_dma_space(&self) -> usize {
        self.buffer_bytes - self.descriptor_bytes()
    }

    /// Counts an underrun and prepares a new transfer when the DMA has sent
    /// every filled descriptor and the transmitter is idle. The samples of a
    /// partly filled descriptor are lost.
    fn check_underrun(&mut self) {
        let limit = self.stopped_dma_space();
        let Transmit::Running(transfer) = &mut self.transmit else {
            return;
        };
        if transfer.available_bytes() <= limit || !transfer.is_done() {
            return;
        }
        let Transmit::Running(transfer) = mem::replace(&mut self.transmit, Transmit::Failed) else {
            return;
        };
        let (transmitter, buffer) = transfer.stop();
        let (descriptors, samples) = buffer.split();
        self.underruns = self.underruns.saturating_add(1);
        if let Ok(buffer) = DmaTxStreamBuf::new(descriptors, samples) {
            self.transmit = Transmit::Ready(transmitter, buffer, 0);
        } else {
            self.transmit = Transmit::Stopped(transmitter);
            self.storage = None;
        }
    }

    fn writable(&mut self) -> usize {
        self.check_underrun();
        let buffer_bytes = self.buffer_bytes;
        let limit = self.stopped_dma_space();
        match &mut self.transmit {
            Transmit::Ready(_, _, filled) => buffer_bytes - *filled,
            // Samples written after the DMA stopped would wait for ever: wait
            // for the transmitter to become idle.
            Transmit::Running(transfer) => {
                let available = transfer.available_bytes();
                if available > limit { 0 } else { available }
            }
            Transmit::Stopped(_) | Transmit::Failed => 0,
        }
    }

    fn running(&self) -> bool {
        matches!(self.transmit, Transmit::Ready(..) | Transmit::Running(_))
    }

    fn write_with(&mut self, fill: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<usize, Error> {
        if self.writable() == 0 {
            return if self.running() {
                Ok(0)
            } else {
                Err(Error::NotStarted)
            };
        }
        match mem::replace(&mut self.transmit, Transmit::Failed) {
            Transmit::Ready(transmitter, mut buffer, filled) => {
                let written = buffer.push_with(|region| {
                    let offered = region.len();
                    fill(region).min(offered)
                });
                if written == 0 {
                    self.transmit = Transmit::Ready(transmitter, buffer, filled);
                    return Ok(0);
                }
                self.port.update_transmitter();
                match transmitter.write(buffer) {
                    Ok(transfer) => self.transmit = Transmit::Running(transfer),
                    Err((_, transmitter, buffer)) => {
                        self.transmit = Transmit::Ready(transmitter, buffer, filled + written);
                        return Err(Error::Other);
                    }
                }
                Ok(written)
            }
            Transmit::Running(mut transfer) => {
                let mut total = 0;
                loop {
                    let mut offered = 0;
                    let written = transfer.push_with(|region| {
                        offered = region.len();
                        fill(region).min(offered)
                    });
                    total += written;
                    if offered == 0 || written < offered {
                        break;
                    }
                }
                self.transmit = Transmit::Running(transfer);
                Ok(total)
            }
            other => {
                self.transmit = other;
                Err(Error::NotStarted)
            }
        }
    }

    fn start(&mut self) -> Result<(), Error> {
        let Transmit::Stopped(_) = self.transmit else {
            return Err(Error::Busy);
        };
        let mut storage = Storage::new(self.buffer_bytes)?;
        // SAFETY: `stop` and `check_underrun` drop the buffer before the storage.
        let buffer = unsafe { storage.buffer() }?;
        let Transmit::Stopped(transmitter) = mem::replace(&mut self.transmit, Transmit::Failed)
        else {
            return Err(Error::Busy);
        };
        self.storage = Some(storage);
        self.transmit = Transmit::Ready(transmitter, buffer, 0);
        self.underruns = 0;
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
            Transmit::Ready(transmitter, ..) | Transmit::Stopped(transmitter) => {
                Transmit::Stopped(transmitter)
            }
            Transmit::Failed => Transmit::Failed,
        };
        self.storage = None;
    }
}

struct Shared {
    state: Mutex<CriticalSectionRawMutex, RefCell<State>>,
    /// Set when a writer finds no space.
    waiting: Signal<CriticalSectionRawMutex, ()>,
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
fn unit_configuration(configuration: &Configuration) -> Result<UnitConfig, Error> {
    let data_format = match (configuration.slot_bits, configuration.sample_bits) {
        (32, 32) => DataFormat::Data32Channel32,
        (32, 24) => DataFormat::Data32Channel24,
        (32, 16) => DataFormat::Data32Channel16,
        (32, 8) => DataFormat::Data32Channel8,
        (16, 16) => DataFormat::Data16Channel16,
        (16, 8) => DataFormat::Data16Channel8,
        (8, 8) => DataFormat::Data8Channel8,
        _ => return Err(Error::Unsupported),
    };
    let channels = match configuration.channels {
        1 => Channels::MONO,
        2 => Channels::STEREO,
        count => Channels::new(count, ((1u32 << count) - 1) as u16, None),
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
pub fn hardware_configuration(configuration: &Configuration) -> Result<TdmConfig, Error> {
    let unit = unit_configuration(configuration)?;
    Ok(TdmConfig::new_tdm_philips()
        .with_tx_config(unit)
        .with_rx_config(unit))
}

/// One I2S transmitter.
pub struct EspI2s {
    shared: &'static Shared,
}

impl I2sController for EspI2s {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            standards: 0b1111,
            roles: 1 << Role::Controller as u8,
            minimum_sample_rate: 8_000,
            maximum_sample_rate: 192_000,
            sample_bits: 0b1111,
            maximum_channels: 16,
            directions: Directions::TRANSMIT,
            transmit_buffer_bytes: self.shared.with(|state| state.buffer_bytes) as u32,
            receive_buffer_bytes: 0,
        }
    }

    fn configuration(&self) -> Configuration {
        self.shared.with(|state| state.configuration)
    }

    fn configure(&mut self, configuration: Configuration) -> Result<(), Error> {
        self.capabilities().check(&configuration)?;
        let unit = unit_configuration(&configuration)?;
        self.shared.with(|state| {
            let Transmit::Stopped(transmitter) = &mut state.transmit else {
                return Err(Error::Busy);
            };
            transmitter
                .apply_config(&unit)
                .map_err(|_| Error::Unsupported)?;
            state.port.update_transmitter();
            state.configuration = configuration;
            Ok(())
        })
    }

    fn start(&mut self) -> Result<(), Error> {
        self.shared.with(State::start)
    }

    fn stop(&mut self) -> Result<(), Error> {
        self.shared.with(State::stop);
        self.shared.notify();
        Ok(())
    }

    fn status(&self) -> Status {
        self.shared.with(|state| {
            state.check_underrun();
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
            self.shared.waiting.signal(());
        }
        writable
    }

    fn readable(&self) -> usize {
        0
    }

    fn write_with(&mut self, fill: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<usize, Error> {
        let result = self.shared.with(|state| state.write_with(fill));
        if result == Ok(0) {
            self.shared.waiting.signal(());
        }
        result
    }

    fn read_with(&mut self, _drain: &mut dyn FnMut(&[u8]) -> usize) -> Result<usize, Error> {
        Err(Error::NotStarted)
    }

    fn set_readiness_callback(&mut self, callback: fn()) {
        self.shared.with(|state| state.callback = Some(callback));
    }
}

/// Waits for a writer that found no space, then checks the ring once for
/// each descriptor period until space is free or the stream stops.
async fn signal_space(shared: &'static Shared) {
    loop {
        shared.waiting.wait().await;
        loop {
            let (ready, period) = shared.with(|state| {
                let frame = state.configuration.frame_bytes();
                (!state.running() || state.writable() >= frame, state.period)
            });
            if ready {
                break;
            }
            Timer::after(period).await;
        }
        shared.notify();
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
    /// The transmit ring: a multiple of 64 bytes from 256 to 16,128.
    pub buffer_bytes: usize,
}

impl EspI2s {
    /// Takes the transmitter of `node` and starts the task that signals free
    /// space. Mount the result with `drivers_peripherals::i2s::mount_i2s`.
    pub async fn new(
        node: Node,
        tasks: &'static Manager,
        task: TaskIdentifier,
    ) -> io_error::Result<Self> {
        let buffer_bytes = node.buffer_bytes;
        if !buffer_bytes.is_multiple_of(64)
            || !(256..=DESCRIPTORS * MAXIMUM_DESCRIPTOR_BYTES).contains(&buffer_bytes)
        {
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
                storage: None,
                underruns: 0,
                period: Duration::from_millis(1),
                callback: None,
            })),
            waiting: Signal::new(),
        }));
        tasks
            .spawn(task, "I2S space", None, async move |_| {
                signal_space(shared).await
            })
            .await?;
        Ok(Self { shared })
    }
}
