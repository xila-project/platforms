//! Board test of the I2S node (feature `i2s-board-test`).
//!
//! At each boot, the test plays a triangle tone of about 440 Hz at 48 kHz
//! for each frame format. Each tone has a 200 ms pause in the middle, which
//! causes an underrun. The test writes 1,024 bytes at a time (whole frames),
//! the write size that stalled the DMA before. When the ring is full, the
//! node returns `WouldBlock` and the test waits for write readiness, at most
//! 500 ms, as an application does with `poll`. It logs the sample rate that
//! the DMA consumes, the underrun counter and one verdict for each format.
//! Listen to the speaker: the tone must sound the same before and after the
//! pause. A frame that restarts at the wrong byte gives noise after it.
//!
//! The test starts at every boot. Build without the feature after the test.
//!
//! Once the login prompt appears, the console leaves out informational
//! messages and limits warnings and errors to a few per second. The test
//! takes longer than the boot, so it logs its results as warnings and its
//! failures as errors. The waits and driver counters of each half also log
//! warnings (feature `i2s-diagnostics` of the driver). The test logs the
//! lines of a case after it stops the stream, 1.1 seconds apart, so that the
//! console limit does not drop them. The console cuts messages at about 195
//! characters, so each line stays shorter.
//!
//! The test waits 10 seconds after the mount, so that the boot does not hold
//! the executor during the test. A heartbeat task sleeps for 1 ms in a loop
//! and logs a warning every 5 seconds with the longest delay of these sleeps.
//! The writer and the task that signals free space run on the same executor,
//! so a long delay there shows that another task held the executor, not that
//! the driver signalled readiness late.

mod write;

use alloc::format;
use core::{
    future::{Future, poll_fn},
    pin::pin,
    sync::atomic::{AtomicBool, Ordering},
    task::Poll,
    time::Duration,
};

use device::i2s::{
    ABI_VERSION, ConfigurationAbi, DIRECTION_TRANSMIT, GET_CAPABILITIES, GET_STATUS,
    ROLE_CONTROLLER, SET_CONFIGURATION, STANDARD_PHILIPS, START, STOP, StatusAbi, VersionAbi,
};
use drivers_espressif::peripherals::i2s::diagnostics::Counters;
use esp_hal::time::Instant;
use write::Waits;
use xila::{
    file_system::{AccessFlags, Flags, ReadyEvents, readiness::ReadinessWaiter},
    io_error::Kind,
    log, task,
    virtual_file_system::{File, FileReadiness, VirtualFileSystem},
};

const VERSION: VersionAbi = VersionAbi {
    version: ABI_VERSION,
    reserved: 0,
};

const SAMPLE_RATE: u32 = 48_000;
/// One period of the tone: 48,000 / 109 is about 440 Hz.
const PERIOD_FRAMES: u32 = 109;
/// 1.5 seconds of samples before and after the pause.
const PLAY_FRAMES: u32 = SAMPLE_RATE * 3 / 2;
const PAUSE: Duration = Duration::from_millis(200);
/// The largest write. The test writes the whole frames that fit.
const WRITE_BYTES: usize = 1024;
/// The longest wait for write readiness: about 100 descriptor periods. A
/// longer wait means that the DMA stopped, for example when the transmitter
/// never reports `TX_IDLE`.
const READINESS_TIMEOUT: Duration = Duration::from_millis(500);

/// The period of the heartbeat.
const HEARTBEAT: Duration = Duration::from_secs(5);
/// The sleep of the heartbeat task, which measures the timer delay.
const PROBE: Duration = Duration::from_millis(1);
/// The time before each result line. The console admits about one warning
/// each second after the login prompt.
const LINE_SPACING: Duration = Duration::from_millis(1100);
/// The wait between the mount and the first case.
const START_DELAY: Duration = Duration::from_secs(10);

/// Set when the test ends, to stop the heartbeat.
static DONE: AtomicBool = AtomicBool::new(false);

/// Sleeps for `PROBE` in a loop until the test ends, and logs a warning
/// every `HEARTBEAT` with the longest time that a sleep took beyond `PROBE`.
/// It uses only the timer, so that a log without heartbeats shows that
/// timers stopped.
pub async fn heartbeat() {
    let start = now();
    let mut next = start + HEARTBEAT;
    let mut longest = Duration::ZERO;
    while !DONE.load(Ordering::Relaxed) {
        let before = now();
        task::sleep(PROBE).await;
        let after = now();
        longest = longest.max((after - before).saturating_sub(PROBE));
        if after >= next {
            log::warning!(
                "I2S board test: heartbeat at {:?}, longest timer delay {longest:?}",
                after - start
            );
            next += HEARTBEAT;
            longest = Duration::ZERO;
        }
    }
}

struct Case {
    name: &'static str,
    sample_bits: u8,
    slot_bits: u8,
    channels: u8,
}

const CASES: [Case; 4] = [
    Case {
        name: "16-bit stereo",
        sample_bits: 16,
        slot_bits: 16,
        channels: 2,
    },
    Case {
        name: "24-bit in 32-bit slots",
        sample_bits: 24,
        slot_bits: 32,
        channels: 2,
    },
    Case {
        name: "32-bit stereo",
        sample_bits: 32,
        slot_bits: 32,
        channels: 2,
    },
    Case {
        name: "8-bit x 8 channels",
        sample_bits: 8,
        slot_bits: 8,
        channels: 8,
    },
];

/// Runs every case on the node `/devices/i2s/<name>`, logs the results and
/// stops the heartbeat.
pub async fn run(virtual_file_system: &VirtualFileSystem, task: task::TaskIdentifier, name: &str) {
    run_cases(virtual_file_system, task, name).await;
    DONE.store(true, Ordering::Relaxed);
}

async fn run_cases(
    virtual_file_system: &VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
) {
    let path = format!("/devices/i2s/{name}");
    log::warning!("I2S board test: starts on {path} in {START_DELAY:?}");
    task::sleep(START_DELAY).await;
    let mut file = match File::open(
        virtual_file_system,
        task,
        path.as_str(),
        Flags::new(AccessFlags::READ_WRITE, None, None),
    )
    .await
    {
        Ok(file) => file,
        Err(error) => {
            log::error!("I2S board test: cannot open {path}: {error:?}");
            return;
        }
    };
    // Silence of one ring sends the last samples of a tone (core#1295).
    let ring_bytes = match file.control(GET_CAPABILITIES, &VERSION).await {
        Ok(capabilities) => capabilities.transmit_buffer_bytes as usize,
        Err(error) => {
            log::error!("I2S board test: GET_CAPABILITIES: {error:?}");
            return;
        }
    };
    let mut passed = 0;
    for case in &CASES {
        match run_case(&mut file, case, ring_bytes).await {
            Ok(true) => passed += 1,
            Ok(false) => {}
            Err((step, error)) => {
                log::error!("I2S board test: {}: FAIL, {step}: {error:?}", case.name);
                log_state(&mut file).await;
            }
        }
        let _ = file.control(STOP, &VERSION).await;
        task::sleep(Duration::from_millis(500)).await;
    }
    let refused = file
        .control(
            SET_CONFIGURATION,
            &configuration(&Case {
                name: "",
                sample_bits: 16,
                slot_bits: 16,
                channels: 3,
            }),
        )
        .await;
    let refused_passes = refused == Err(Kind::Unsupported);
    task::sleep(LINE_SPACING).await;
    log::warning!(
        "I2S board test: 3 channels: {} (expected Unsupported)",
        verdict(refused_passes)
    );
    task::sleep(LINE_SPACING).await;
    log::warning!(
        "I2S board test: done, {} of {} checks pass. Check the first three tones by ear.",
        passed + usize::from(refused_passes),
        CASES.len() + 1
    );
}

/// Logs the stream status and the write readiness after a failure.
async fn log_state(file: &mut File<'_>) {
    let readiness = file
        .as_synchronous_file_mut()
        .readiness()
        .events(ReadyEvents::WRITE);
    let status = file.control(GET_STATUS, &VERSION).await;
    // The failure lines before this one can use the whole burst of the
    // console. The state is read first, so the wait does not change it.
    task::sleep(LINE_SPACING).await;
    match status {
        Ok(status) => log::error!(
            "I2S board test: state: running {}, writable {}, underruns {}, write readiness {readiness:?}",
            status.running,
            status.writable,
            status.underruns,
        ),
        Err(error) => log::error!(
            "I2S board test: state: GET_STATUS {error:?}, write readiness {readiness:?}"
        ),
    }
}

/// The time since boot, as the write loop reads it.
fn now() -> Duration {
    Duration::from_micros(Instant::now().duration_since_epoch().as_micros())
}

fn configuration(case: &Case) -> ConfigurationAbi {
    ConfigurationAbi {
        version: ABI_VERSION,
        standard: STANDARD_PHILIPS,
        role: ROLE_CONTROLLER,
        sample_rate: SAMPLE_RATE,
        sample_bits: case.sample_bits,
        slot_bits: case.slot_bits,
        channels: case.channels,
        directions: DIRECTION_TRANSMIT,
    }
}

const fn verdict(passes: bool) -> &'static str {
    if passes { "PASS" } else { "FAIL" }
}

/// Plays one case and returns true when it passes. An error names the
/// step that failed.
async fn run_case(
    file: &mut File<'_>,
    case: &Case,
    ring_bytes: usize,
) -> Result<bool, (&'static str, Kind)> {
    file.control(SET_CONFIGURATION, &configuration(case))
        .await
        .map_err(|error| ("SET_CONFIGURATION", error))?;
    file.control(START, &VERSION)
        .await
        .map_err(|error| ("START", error))?;
    let second_start = file.control(START, &VERSION).await;
    log::information!("I2S board test: {}: started", case.name);
    let mut tone = Tone::new(case);
    let start = Counters::read();
    let mut first_waits = Waits::default();
    let mut second_waits = Waits::default();
    let mut middle = start;
    let mut end = start;
    // The waits and the counter checkpoints stay outside the steps, so
    // that a failed step can log them.
    let steps = async {
        let rate = tone
            .play(file, PLAY_FRAMES, &mut first_waits)
            .await
            .map_err(|error| ("write before the pause", error))?;
        middle = Counters::read();
        task::sleep(PAUSE).await;
        tone.play(file, PLAY_FRAMES, &mut second_waits)
            .await
            .map_err(|error| ("write after the pause", error))?;
        tone.silence(file, ring_bytes, &mut second_waits)
            .await
            .map_err(|error| ("write of silence", error))?;
        end = Counters::read();
        let status: StatusAbi = file
            .control(GET_STATUS, &VERSION)
            .await
            .map_err(|error| ("GET_STATUS", error))?;
        file.control(STOP, &VERSION)
            .await
            .map_err(|error| ("STOP", error))?;
        Ok((rate, status))
    }
    .await;
    let (rate, status) = match steps {
        Ok((rate, status)) => (rate, status),
        Err((step, error)) => {
            // The waits and the counters of the run show why the
            // transmitter stopped.
            let counters = Counters::read().since(start);
            // Two lines, because the console cuts long lines.
            log::error!(
                "I2S board test: {}: {step}: waits {}, max {:?}",
                case.name,
                first_waits.waits.saturating_add(second_waits.waits),
                first_waits.longest.max(second_waits.longest),
            );
            log::error!(
                "I2S board test: {}: starts {}, failed {}; stops empty {}, queued {} ({} B); idle {}",
                case.name,
                counters.starts,
                counters.start_failures,
                counters.empty_stops,
                counters.queued_stops,
                counters.queued_bytes,
                counters.transient_idle,
            );
            return Err((step, error));
        }
    };
    // 1 % of the sample rate.
    let rate_passes = rate.abs_diff(SAMPLE_RATE) <= SAMPLE_RATE / 100;
    let underruns_pass = status.underruns == 1;
    let busy_passes = second_start == Err(Kind::ResourceBusy);
    let passes = rate_passes && underruns_pass && busy_passes;
    // The stream has stopped, so the spaced lines cannot cause an underrun.
    report_half(case, 1, first_waits, middle.since(start)).await;
    report_half(case, 2, second_waits, end.since(middle)).await;
    task::sleep(LINE_SPACING).await;
    // Expected: a rate within 1 %, 1 underrun and `ResourceBusy`.
    log::warning!(
        "I2S board test: {}: {} (rate {rate} Hz {}, underruns {} {}, second START {})",
        case.name,
        verdict(passes),
        verdict(rate_passes),
        status.underruns,
        verdict(underruns_pass),
        verdict(busy_passes),
    );
    Ok(passes)
}

/// Logs the waits and the driver counters of one half of a case, after
/// `LINE_SPACING`: the waits for readiness and the longest one, the starts
/// and failed starts, the stops with an empty ring, the stops with queued
/// descriptors and their bytes, and the transient `TX_IDLE` reads.
async fn report_half(case: &Case, half: u8, waits: Waits, counters: Counters) {
    task::sleep(LINE_SPACING).await;
    log::warning!(
        "I2S board test: {}: half {half}: waits {}, max {:?}; starts {}, failed {}; stops empty {}, queued {} ({} B); idle {}",
        case.name,
        waits.waits,
        waits.longest,
        counters.starts,
        counters.start_failures,
        counters.empty_stops,
        counters.queued_stops,
        counters.queued_bytes,
        counters.transient_idle,
    );
}

struct Tone {
    frame_bytes: usize,
    sample_bytes: usize,
    amplitude: i64,
    phase: u32,
}

impl Tone {
    fn new(case: &Case) -> Self {
        let sample_bytes = usize::from(case.sample_bits / 8);
        Self {
            frame_bytes: sample_bytes * usize::from(case.channels),
            sample_bytes,
            // One eighth of full scale.
            amplitude: 1 << (case.sample_bits - 4),
            phase: 0,
        }
    }

    /// The next sample of the triangle wave.
    fn next_sample(&mut self) -> i64 {
        let period = i64::from(PERIOD_FRAMES);
        let position = i64::from(self.phase);
        self.phase = (self.phase + 1) % PERIOD_FRAMES;
        let ramp = if position < period / 2 {
            position
        } else {
            period - position
        };
        -self.amplitude + 2 * self.amplitude * ramp / (period / 2)
    }

    /// Writes `frames` frames of the tone and returns the sample rate that
    /// the DMA consumed during the last two thirds. The ring is full then,
    /// so each write waits for the DMA, and the frames written in that time
    /// equal the frames consumed to within one write. The time includes the
    /// gaps after underruns, in which the DMA consumes nothing, so each
    /// underrun lowers the rate.
    async fn play(
        &mut self,
        file: &mut File<'_>,
        frames: u32,
        waits: &mut Waits,
    ) -> Result<u32, Kind> {
        let mut chunk = [0u8; WRITE_BYTES];
        let chunk_frames = WRITE_BYTES / self.frame_bytes;
        let mut written: u32 = 0;
        let mut measure: Option<(Instant, u32)> = None;
        while written < frames {
            let count = chunk_frames.min((frames - written) as usize);
            let bytes = count * self.frame_bytes;
            for frame in chunk[..bytes].chunks_exact_mut(self.frame_bytes) {
                let value = self.next_sample().to_le_bytes();
                for sample in frame.chunks_exact_mut(self.sample_bytes) {
                    sample.copy_from_slice(&value[..self.sample_bytes]);
                }
            }
            write_all(file, &chunk[..bytes], waits).await?;
            written += count as u32;
            if measure.is_none() && written >= frames / 3 {
                measure = Some((Instant::now(), written));
            }
        }
        let Some((start, start_frames)) = measure else {
            return Ok(0);
        };
        let microseconds = start.elapsed().as_micros().max(1);
        Ok((u64::from(written - start_frames) * 1_000_000 / microseconds) as u32)
    }

    /// Writes at least `ring_bytes` of silence in whole frames, so that the
    /// last samples of the tone are sent.
    async fn silence(
        &mut self,
        file: &mut File<'_>,
        ring_bytes: usize,
        waits: &mut Waits,
    ) -> Result<(), Kind> {
        let chunk = [0u8; WRITE_BYTES];
        let whole = WRITE_BYTES / self.frame_bytes * self.frame_bytes;
        let mut remaining = ring_bytes.div_ceil(self.frame_bytes) * self.frame_bytes;
        while remaining > 0 {
            let bytes = remaining.min(whole);
            write_all(file, &chunk[..bytes], waits).await?;
            remaining -= bytes;
        }
        Ok(())
    }
}

/// Writes all of `buffer`. The node does not wait, also for a blocking
/// opening: a full ring returns `WouldBlock`. The test then waits for write
/// readiness, as an application does with `poll`. `write::write_all` keeps
/// the bound of `READINESS_TIMEOUT` also when readiness returns at once.
async fn write_all(file: &mut File<'_>, buffer: &[u8], waits: &mut Waits) -> Result<(), Kind> {
    let readiness = file.as_synchronous_file_mut().readiness();
    write::write_all(
        buffer,
        READINESS_TIMEOUT,
        now,
        async |part: &[u8]| file.write(part).await,
        async |limit| wait_writable(&readiness, limit).await,
        waits,
    )
    .await
}

/// Waits until the node reports write readiness, at most `limit`. The waiter
/// registers before each probe, so that a notification between the two is
/// not lost.
async fn wait_writable(readiness: &FileReadiness, limit: Duration) -> Result<(), Kind> {
    let waiter = pin!(ReadinessWaiter::default());
    let mut timeout = pin!(task::sleep(limit));
    poll_fn(|context| {
        if let Err(error) = waiter.as_ref().register(context.waker()) {
            return Poll::Ready(Err(error));
        }
        match readiness.events(ReadyEvents::WRITE) {
            Ok((events, _)) if events.contains(ReadyEvents::WRITE) => Poll::Ready(Ok(())),
            Ok(_) if timeout.as_mut().poll(context).is_ready() => Poll::Ready(Err(Kind::TimedOut)),
            Ok(_) => Poll::Pending,
            Err(error) => Poll::Ready(Err(error)),
        }
    })
    .await
}
