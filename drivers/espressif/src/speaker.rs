//! PCM playback through I2S transmit DMA on the ESP32-S3.

use alloc::boxed::Box;
use core::{
    alloc::Layout,
    cell::RefCell,
    mem::MaybeUninit,
    pin::Pin,
    ptr::NonNull,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    task::{Context as TaskContext, Poll},
};

use audio::{AudioStreamDevice, AudioSystem, OutputHandle, StreamHandle};
use device::{
    audio::{START, STOP},
    kind,
};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{
    Async,
    dma::{DmaDescriptor, DmaTxStreamBuf, aligned::DmaAlignedMut},
    i2s::master::{ConfigError, I2sTx, I2sTxDmaTransfer, TdmConfig},
    time::Rate,
};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommand, ControlCommandIdentifier,
    MountOperations, Size, define_command,
};
use io_error::{Kind as IoErrorKind, Result};
use memory::{CapabilityFlags, global_manager};
use shared::AnyByLayout;
use task::{Manager, TaskIdentifier};
use virtual_file_system::VirtualFileSystem;

const SAMPLE_RATE: u32 = 48_000;
const FRAMES: usize = 256;
const MIX_FRAME_BYTES: usize = 2 * size_of::<f32>();
const MIX_BYTES: usize = FRAMES * MIX_FRAME_BYTES;
const TRANSMIT_BYTES: usize = FRAMES * 2 * size_of::<i16>();
const DESCRIPTOR_COUNT: usize = 8;
const DMA_BUFFER_BYTES: usize = DESCRIPTOR_COUNT * TRANSMIT_BYTES;

// Allow one more descriptor after the ring to drain the I2S FIFO.
const DRAIN_BLOCKS: usize = DESCRIPTOR_COUNT + 1;
const STREAMS: usize = 4;
const STREAM_BYTES: usize = 4096;
const PLAYBACK_PATH: &str = "/devices/audio/playback";
/// How long the refill waits for the next descriptor end-of-frame interrupt
/// before treating the transfer as stalled.
const REFILL_TIMEOUT: Duration = Duration::from_millis(100);
/// Consecutive failed restarts after which the device reports `DeviceUnavailable`.
const MAX_RESTART_ATTEMPTS: usize = 8;
/// Underrun log lines are limited to one per interval.
const LOG_INTERVAL: Duration = Duration::from_secs(1);

// Platform extension of the audio device kind: total recovered DMA underruns.
define_command!(GET_UNDERRUNS, Read, kind::AUDIO, 0x08, (), u32);

type System = AudioSystem<STREAMS, STREAM_BYTES, FRAMES, 1, MIX_BYTES>;
type Output = OutputHandle<'static, STREAMS, STREAM_BYTES, FRAMES, 1, MIX_BYTES>;
type Stream = StreamHandle<'static, STREAMS, STREAM_BYTES, FRAMES, 1, MIX_BYTES>;
type StreamDevice = AudioStreamDevice<STREAMS, STREAM_BYTES, FRAMES, 1, MIX_BYTES>;
type Transfer = I2sTxDmaTransfer<'static, Async, DmaTxStreamBuf>;
type Session = (DmaAllocation, Box<MaybeUninit<[u8; MIX_BYTES]>>);

/// The board transmitter or the error returned when configuring it.
pub type Transmitter = core::result::Result<I2sTx<'static, Async>, ConfigError>;

/// The on-wire format for the amplifier.
pub fn configuration() -> TdmConfig {
    TdmConfig::new_tdm_philips().with_sample_rate(Rate::from_hz(SAMPLE_RATE))
}

// esp-hal requires word alignment for both arrays in internal SRAM.
#[repr(C, align(4))]
struct DmaStorage {
    samples: [u8; DMA_BUFFER_BYTES],
    descriptors: [DmaDescriptor; DESCRIPTOR_COUNT],
}

struct DmaAllocation(NonNull<DmaStorage>);

// SAFETY: the allocation moves from the task that writes, starts or flushes
// a stream to the output task. Only the output task accesses it.
unsafe impl Send for DmaAllocation {}

impl DmaAllocation {
    fn new() -> Result<Self> {
        let capabilities = CapabilityFlags::DirectMemoryAccess | CapabilityFlags::AlwaysAccessible;
        // SAFETY: the layout has nonzero size. The allocation owns both arrays.
        let pointer =
            unsafe { global_manager().allocate(capabilities, Layout::new::<DmaStorage>()) };
        Ok(Self(
            NonNull::new(pointer.cast()).ok_or(IoErrorKind::OutOfMemory)?,
        ))
    }

    /// The caller must stop DMA and release the buffer before dropping this allocation.
    unsafe fn buffer(&mut self) -> Result<DmaTxStreamBuf> {
        let storage = self.0.as_ptr();
        // SAFETY: these fields are disjoint, aligned, and initialized before we
        // form the references. The caller keeps this allocation alive while
        // esp-hal holds its references.
        let (samples, descriptors) = unsafe {
            let samples = &raw mut (*storage).samples;
            samples.write_bytes(0, 1);
            let descriptors = &raw mut (*storage).descriptors;
            descriptors.write([DmaDescriptor::EMPTY; DESCRIPTOR_COUNT]);
            (&mut *samples, &mut *descriptors)
        };
        let samples = DmaAlignedMut::new(samples).map_err(|_| IoErrorKind::DeviceUnavailable)?;
        let descriptors =
            DmaAlignedMut::new(descriptors).map_err(|_| IoErrorKind::DeviceUnavailable)?;
        DmaTxStreamBuf::new(descriptors.unsize(), samples.unsize())
            .map_err(|_| IoErrorKind::DeviceUnavailable)
    }
}

impl Drop for DmaAllocation {
    fn drop(&mut self) {
        // SAFETY: the owner releases the DMA buffer before freeing its storage.
        unsafe { global_manager().deallocate(self.0.as_ptr().cast(), Layout::new::<DmaStorage>()) };
    }
}

// Open must also handle allocation failures for the context and its stream.
fn allocate_context<T>() -> Result<Box<MaybeUninit<T>>> {
    const { assert!(size_of::<T>() != 0) };
    let layout = Layout::new::<T>();
    // SAFETY: alloc and Box use the same allocator. MaybeUninit needs no initialization.
    let pointer = unsafe { alloc::alloc::alloc(layout) };
    let pointer = NonNull::new(pointer.cast()).ok_or(IoErrorKind::OutOfMemory)?;
    Ok(unsafe { Box::from_raw(pointer.as_ptr()) })
}

struct Activity {
    allocated: bool,
    open: usize,
    closing: [Option<Stream>; STREAMS],
}

impl Activity {
    /// Returns true while the next block can hold audio: a started stream has
    /// queued frames, or a closed stream still drains. An open stream with an
    /// empty queue gives silence, so the output can stop. While a writer holds
    /// the mixer lock, frames can arrive, so the output continues.
    fn needs_mixing(&self, system: &System) -> bool {
        self.closing.iter().any(Option::is_some)
            || (self.open != 0 && system.has_queued_frames().unwrap_or(true))
    }
}

/// State shared between the playback device and the DMA task.
struct State {
    failed: AtomicBool,
    underruns: AtomicU32,
    activity: Mutex<CriticalSectionRawMutex, RefCell<Activity>>,
    start: Signal<CriticalSectionRawMutex, Session>,
}

impl State {
    const fn new() -> Self {
        Self {
            failed: AtomicBool::new(false),
            underruns: AtomicU32::new(0),
            activity: Mutex::new(RefCell::new(Activity {
                allocated: false,
                open: 0,
                closing: [const { None }; STREAMS],
            })),
            start: Signal::new(),
        }
    }

    fn fail(&self) {
        self.activity.lock(|activity| {
            self.failed.store(true, Ordering::Release);
            activity.borrow_mut().closing.fill_with(|| None);
        });
    }

    fn release_drained_streams(&self) {
        self.activity.lock(|activity| {
            for entry in &mut activity.borrow_mut().closing {
                if entry.as_ref().is_some_and(|stream| stream.flush().is_ok()) {
                    *entry = None;
                }
            }
        });
    }

    /// Increments the underrun count, saturating at the payload width, and
    /// returns the new value.
    fn count_underrun(&self) -> u32 {
        self.underruns
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                count.checked_add(1)
            })
            .map(|count| count + 1)
            .unwrap_or(u32::MAX)
    }
}

/// Creates the mixer in the heap and keeps it for the life of the firmware.
///
/// The mixer holds about 20 KiB of PCM queues. When `mount` built it, link-time
/// optimization inlined that code into the start future of the firmware, and
/// the frame of that future kept two 16 KiB copies of the stream queues. The
/// frame stays on the main stack during the whole boot, and the WT32-SC01 Plus
/// main stack overflowed (platforms#422). Here the mixer is built in a frame
/// that exists only during this call. The uninitialized box lets the compiler
/// write the mixer into the heap with a single stack copy.
#[inline(never)]
fn new_system() -> Result<Pin<&'static System>> {
    let mut system = Box::<System>::new_uninit();
    system.write(System::new()?);
    // SAFETY: `write` initialized the mixer.
    let system = Box::leak(unsafe { system.assume_init() });
    Ok(Pin::static_ref(system))
}

/// Mounts the PCM device and starts its DMA task. The task runs the I2S DMA
/// only while a started stream has queued frames: a write, a start or a flush
/// that leaves such frames starts it, and it stops after the drain blocks when
/// no started stream has queued frames. An open stream that plays nothing then
/// costs no processor time. A DMA underrun is recovered
/// by the task; only a failure that a restart cannot fix, such as a restart
/// that keeps failing or a mixer error, reports an I/O error, including to
/// clients with an open stream.
pub async fn mount(
    transmitter: Transmitter,
    file_system: &'static VirtualFileSystem,
    tasks: &'static Manager,
    task: TaskIdentifier,
) -> Result<()> {
    // A device that cannot play is not mounted.
    let transmitter = transmitter.map_err(|error| {
        log::error!("I2S configuration failed: {error:?}");
        IoErrorKind::DeviceUnavailable
    })?;
    let system = new_system()?;
    let output = system.open_output()?;
    static STATE: State = State::new();
    // The task starts before the mount. It waits until the device signals it,
    // so a mount that fails leaves no stream and no DMA buffer behind.
    tasks
        .spawn(task, "Speaker output", None, async move |_| {
            if let Err(error) = transmit(transmitter, system, output, &STATE).await {
                STATE.fail();
                log::error!("I2S playback failed: {error}");
            }
        })
        .await
        .map_err(IoErrorKind::from)?;
    file_system
        .mount_character_device(
            task,
            PLAYBACK_PATH,
            Playback {
                device: StreamDevice::new(system),
                system,
                state: &STATE,
            },
        )
        .await?;
    Ok(())
}

async fn transmit(
    mut transmitter: I2sTx<'static, Async>,
    system: Pin<&'static System>,
    mut output: Output,
    state: &'static State,
) -> core::result::Result<(), &'static str> {
    let mut last_underrun_log: Option<Instant> = None;
    loop {
        // No DMA or timer runs while this task waits for audio to play.
        let (allocation, mixed) = state.start.wait().await;
        transmitter = transmit_session(
            transmitter,
            allocation,
            mixed,
            system,
            &mut output,
            state,
            &mut last_underrun_log,
        )
        .await?;
    }
}

async fn transmit_session(
    transmitter: I2sTx<'static, Async>,
    mut allocation: DmaAllocation,
    mixed: Box<MaybeUninit<[u8; MIX_BYTES]>>,
    system: Pin<&'static System>,
    output: &mut Output,
    state: &'static State,
    last_underrun_log: &mut Option<Instant>,
) -> core::result::Result<I2sTx<'static, Async>, &'static str> {
    #[cfg(all(feature = "power-management", feature = "esp32s3"))]
    let _sleep_lock = task::power::SleepLock::acquire(task::power::LockClass::Audio);
    let mut mixed = Box::write(mixed, [0; MIX_BYTES]);
    // SAFETY: transfer drops before allocation, including on error and
    // cancellation. The normal stop path releases the buffer explicitly.
    let buffer = unsafe { allocation.buffer() }.map_err(|_| "could not prepare transmit DMA")?;
    let mut transfer = transmitter
        .write(buffer)
        .map_err(|_| "could not start transmit DMA")?;
    let mut drain = DRAIN_BLOCKS;

    loop {
        let waited = with_timeout(REFILL_TIMEOUT, transfer.wait_for_available_async()).await;
        match waited {
            Ok(Ok(())) => {
                let available_blocks = transfer.available_bytes() / TRANSMIT_BYTES;
                for _ in 0..available_blocks {
                    let needs_mixing = state
                        .activity
                        .lock(|activity| activity.borrow().needs_mixing(&system));
                    if needs_mixing {
                        mix_block(system, output, &mut mixed)?;
                        state.release_drained_streams();
                        drain = DRAIN_BLOCKS;
                        transfer.push_with(|block| {
                            encode_block(&mut block[..TRANSMIT_BYTES], &mixed);
                            TRANSMIT_BYTES
                        });
                    } else {
                        // Count each returned descriptor after the last block of
                        // audio. Fill it with silence so DMA keeps clocking the FIFO.
                        transfer.push_with(|block| {
                            block[..TRANSMIT_BYTES].fill(0);
                            TRANSMIT_BYTES
                        });
                        drain = drain.saturating_sub(1);
                    }
                }

                if drain == 0 {
                    // Serialize the last idle check with `start_output`. A write
                    // or a start that wins this race keeps the existing transfer
                    // and its allocation.
                    match state.activity.lock(|activity| {
                        let mut activity = activity.borrow_mut();
                        if activity.needs_mixing(&system) {
                            return Err((transfer, allocation, mixed));
                        }
                        let (transmitter, _) = transfer.stop();
                        drop(allocation);
                        drop(mixed);
                        activity.allocated = false;
                        Ok(transmitter)
                    }) {
                        Ok(transmitter) => return Ok(transmitter),
                        Err(reused) => (transfer, allocation, mixed) = reused,
                    }
                }
            }
            // The DMA consumed every descriptor (TotalEof) or the refill ran
            // late: recover instead of failing the device.
            Ok(Err(_)) | Err(_) => {
                let underruns = state.count_underrun();
                let now = Instant::now();
                if last_underrun_log.is_none_or(|last| now - last >= LOG_INTERVAL) {
                    log::warning!("I2S DMA underrun count {underruns}; the transfer was restarted");
                    *last_underrun_log = Some(now);
                }
                transfer = restart(transfer, system, output, &mut mixed).await?;
                state.release_drained_streams();
                drain = DRAIN_BLOCKS;
            }
        }
    }
}

/// Stops a stalled transfer, refills the whole DMA buffer with silence plus the
/// next mixed block and restarts the transfer. Fails only when the restart
/// itself keeps failing, which a larger buffer would not fix.
async fn restart(
    transfer: Transfer,
    system: Pin<&'static System>,
    output: &mut Output,
    mixed: &mut [u8; MIX_BYTES],
) -> core::result::Result<Transfer, &'static str> {
    let (mut transmitter, buffer) = transfer.stop();
    let (descriptors, mut storage) = buffer.split();
    // Silence everywhere, then the next mixed block in the first descriptor.
    storage.fill(0);
    mix_block(system, output, mixed)?;
    encode_block(&mut storage[..TRANSMIT_BYTES], mixed);
    let mut buffer = DmaTxStreamBuf::new(descriptors, storage)
        .map_err(|_| "could not rebuild the DMA stream buffer")?;
    for attempt in 1..=MAX_RESTART_ATTEMPTS {
        match transmitter.write(buffer) {
            Ok(transfer) => return Ok(transfer),
            Err((_, returned_transmitter, returned_buffer)) => {
                transmitter = returned_transmitter;
                buffer = returned_buffer;
                log::error!("I2S DMA restart attempt {attempt} of {MAX_RESTART_ATTEMPTS} failed");
                if attempt < MAX_RESTART_ATTEMPTS {
                    Timer::after(Duration::from_millis(1)).await;
                }
            }
        }
    }
    Err("transmit DMA restart failed repeatedly")
}

/// Mixes the next block into `mixed`, or silence while a writer holds the
/// mixer lock.
fn mix_block(
    system: Pin<&'static System>,
    output: &mut Output,
    mixed: &mut [u8; MIX_BYTES],
) -> core::result::Result<(), &'static str> {
    match system.mix_next_block() {
        Ok(()) => {
            let read = output.with_consumer(|consumer| consumer.read(mixed));
            if read != mixed.len() {
                return Err("the mixer did not produce a complete block");
            }
        }
        // Preserve queued PCM when a writer owns the mixer lock.
        Err(IoErrorKind::WouldBlock) => mixed.fill(0),
        Err(_) => return Err("the mixer reported an error"),
    }
    Ok(())
}

/// Encodes one mixed stereo F32 block as mono I16, sent in both TDM slots.
fn encode_block(destination: &mut [u8], mixed: &[u8; MIX_BYTES]) {
    let (frames, _) = destination.as_chunks_mut::<4>();
    for (input, frame) in mixed.as_chunks::<MIX_FRAME_BYTES>().0.iter().zip(frames) {
        let left = f32::from_le_bytes(*input.first_chunk().unwrap());
        let right = f32::from_le_bytes(*input.last_chunk().unwrap());
        let mono = ((left * 0.5 + right * 0.5) * 32768.0) as i16;
        let [low, high] = mono.to_le_bytes();
        *frame = [low, high, low, high];
    }
}

struct Playback {
    device: StreamDevice,
    system: Pin<&'static System>,
    state: &'static State,
}

struct PlaybackStream {
    context: Context,
    started: bool,
    state: &'static State,
}

impl Drop for PlaybackStream {
    fn drop(&mut self) {
        let stream = self.context.take_private_data_of_type::<Stream>();
        self.state.activity.lock(|activity| {
            let mut activity = activity.borrow_mut();
            activity.open -= 1;
            // Only the running output task releases closing streams. Without
            // it, the stream releases its mixer slot here, with its queue.
            if self.started && activity.allocated && !self.state.failed.load(Ordering::Acquire) {
                // A closing stream still owns its mixer slot, so a free entry
                // always exists for a stream that is moving out of a context.
                if let Some(entry) = activity.closing.iter_mut().find(|entry| entry.is_none()) {
                    *entry = stream.map(|stream| *stream);
                }
            }
        });
    }
}

impl Playback {
    fn check_output(&self) -> Result<()> {
        if self.state.failed.load(Ordering::Acquire) {
            return Err(IoErrorKind::DeviceUnavailable);
        }
        Ok(())
    }

    /// Starts the DMA task when it is stopped and a started stream has queued
    /// frames. Call it after an operation that can give a started stream
    /// queued frames: the task stops only when it finds none under the
    /// activity lock, so it cannot miss them.
    fn start_output(&self) -> Result<()> {
        let allocation = self.state.activity.lock(|activity| -> Result<_> {
            self.check_output()?;
            let mut activity = activity.borrow_mut();
            if activity.allocated || !activity.needs_mixing(&self.system) {
                return Ok(None);
            }
            let allocation = DmaAllocation::new()?;
            let mixed = allocate_context::<[u8; MIX_BYTES]>()?;
            activity.allocated = true;
            Ok(Some((allocation, mixed)))
        })?;
        if let Some(allocation) = allocation {
            self.state.start.signal(allocation);
        }
        Ok(())
    }
}

impl BaseOperations for Playback {
    fn open(&self, context: &mut Context) -> Result<()> {
        self.check_output()?;
        if context.get_private_data().is_some() {
            return Err(IoErrorKind::BadDescriptor);
        }
        let stream = self.system.get_ref().open_stream()?;
        let stream = Box::write(allocate_context()?, stream);
        let playback_stream = allocate_context()?;
        self.state.activity.lock(|activity| -> Result<_> {
            self.check_output()?;
            activity.borrow_mut().open += 1;
            Ok(())
        })?;

        let mut inner = Context::new_empty();
        inner.set_private_data(stream);
        context.set_private_data(Box::write(
            playback_stream,
            PlaybackStream {
                context: inner,
                started: false,
                state: self.state,
            },
        ));
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        context
            .take_private_data_of_type::<PlaybackStream>()
            .map(drop)
            .ok_or(IoErrorKind::BadDescriptor)
    }

    fn read(
        &self,
        _context: &mut Context,
        _task: &mut TaskContext<'_>,
        _buffer: &mut [u8],
        _position: Size,
    ) -> Poll<Result<usize>> {
        Poll::Ready(Err(IoErrorKind::Unsupported))
    }

    fn write(
        &self,
        context: &mut Context,
        task: &mut TaskContext<'_>,
        buffer: &[u8],
        position: Size,
    ) -> Poll<Result<usize>> {
        self.check_output()?;
        let stream = context
            .get_private_data_mutable_of_type::<PlaybackStream>()
            .ok_or(IoErrorKind::BadDescriptor)?;
        let result = self
            .device
            .write(&mut stream.context, task, buffer, position);
        // A failed start after accepted frames still reports the progress.
        // The frames stay queued, and the next write, start or flush starts
        // the output again.
        if let Poll::Ready(Ok(count)) = result
            && let Err(error) = self.start_output()
            && count == 0
        {
            return Poll::Ready(Err(error));
        }
        result
    }

    fn flush(&self, context: &mut Context, task: &mut TaskContext<'_>) -> Poll<Result<()>> {
        self.check_output()?;
        let stream = context
            .get_private_data_mutable_of_type::<PlaybackStream>()
            .ok_or(IoErrorKind::BadDescriptor)?;
        self.start_output()?;
        self.device.flush(&mut stream.context, task)
    }

    fn control(
        &self,
        context: &mut Context,
        task: &mut TaskContext<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        // The underrun count stays readable after a fatal failure.
        if command == GET_UNDERRUNS::IDENTIFIER {
            return file_system::ready(|| {
                GET_UNDERRUNS::cast_input(input)?;
                *GET_UNDERRUNS::cast_output(output)? = self.state.underruns.load(Ordering::Relaxed);
                Ok(())
            });
        }
        self.check_output()?;
        let stream = context
            .get_private_data_mutable_of_type::<PlaybackStream>()
            .ok_or(IoErrorKind::BadDescriptor)?;
        let result = self
            .device
            .control(&mut stream.context, task, command, input, output);
        if matches!(result, Poll::Ready(Ok(()))) {
            match command {
                START::IDENTIFIER => {
                    if let Err(error) = self.start_output() {
                        // A failed START leaves the stream paused. Clear the
                        // flag only when the pause succeeds, so that it
                        // matches the state of the Core stream.
                        if let Some(handle) = stream.context.get_private_data_of_type::<Stream>()
                            && handle.stop().is_ok()
                        {
                            stream.started = false;
                        }
                        return Poll::Ready(Err(error));
                    }
                    stream.started = true;
                }
                STOP::IDENTIFIER => stream.started = false,
                _ => {}
            }
        }
        result
    }

    fn clone_context(&self, context: &Context) -> Result<Context> {
        self.device.clone_context(context)
    }
}

impl MountOperations for Playback {}
impl CharacterDevice for Playback {}
