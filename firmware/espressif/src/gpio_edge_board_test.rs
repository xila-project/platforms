//! Board test of the GPIO edge events (feature `gpio-events-board-test`,
//! platforms#563). It drives its own inputs, so it needs two jumpers on the
//! Extended IO connector of the WT32-SC01 Plus and no button:
//!
//! - connector pin 5 (GPIO 12, output) to pin 6 (GPIO 13, input);
//! - connector pin 4 (GPIO 11, PWM) to pin 3 (GPIO 10, input).
//!
//! It runs once at each boot, 10 seconds after the start. Build without the
//! feature after the test.
//!
//! An interactive console limits warnings and errors to a few per second, so
//! the result lines are warnings, 1.1 seconds apart.

use core::{
    future::{Future, poll_fn},
    pin::{Pin, pin},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    task::Poll,
    time::Duration,
};

use device::{
    gpio::{ABI_VERSION, CONFIGURE, ConfigureAbi, RELEASE, VersionAbi},
    pwm::{PwmDutyPermilleAbi, PwmFrequencyAbi, SET_DUTY_PERMILLE, SET_FREQUENCY},
};
use esp_hal::time::Instant;
use xila::{
    file_system::{AccessFlags, Flags, ReadyEvents, readiness::ReadinessWaiter},
    io_error::Kind,
    log, task,
    virtual_file_system::{File, VirtualFileSystem},
};

const INPUT: u8 = 0;
const OUTPUT: u8 = 1;
const RISING: u8 = 1;
const FALLING: u8 = 2;
const BOTH: u8 = 3;

const VERSION: VersionAbi = VersionAbi {
    version: ABI_VERSION,
    reserved: 0,
};

/// The wait between the mount and the first check.
const START_DELAY: Duration = Duration::from_secs(10);
/// The longest wait for one edge.
const EDGE_TIMEOUT: Duration = Duration::from_secs(1);
const LINE_SPACING: Duration = Duration::from_millis(1100);
/// The fast signal and the time that the test reads it.
const FAST_HZ: u32 = 10_000;
const FAST_DURATION: Duration = Duration::from_secs(5);
/// The sleep of the heartbeat task, which measures the timer delay.
const PROBE: Duration = Duration::from_millis(1);

static DONE: AtomicBool = AtomicBool::new(false);
/// The longest timer delay of the heartbeat, in microseconds.
static LONGEST_DELAY: AtomicU32 = AtomicU32::new(0);

fn now() -> Duration {
    Duration::from_micros(Instant::now().duration_since_epoch().as_micros())
}

/// Sleeps for `PROBE` in a loop until the test ends and keeps the longest
/// time that a sleep took beyond `PROBE`.
pub async fn heartbeat() {
    while !DONE.load(Ordering::Relaxed) {
        let before = now();
        task::sleep(PROBE).await;
        let delay = (now() - before).saturating_sub(PROBE).as_micros() as u32;
        LONGEST_DELAY.fetch_max(delay, Ordering::Relaxed);
    }
}

/// The output of `future`, or `None` when it takes longer than `limit`.
async fn within<F: Future>(future: Pin<&mut F>, limit: Duration) -> Option<F::Output> {
    let mut future = future;
    let mut timeout = pin!(task::sleep(limit));
    poll_fn(|context| {
        if let Poll::Ready(output) = future.as_mut().poll(context) {
            return Poll::Ready(Some(output));
        }
        timeout.as_mut().poll(context).map(|()| None)
    })
    .await
}

/// Polls `future` once.
async fn poll_once<F: Future>(mut future: Pin<&mut F>) -> Option<F::Output> {
    poll_fn(|context| {
        Poll::Ready(match future.as_mut().poll(context) {
            Poll::Ready(output) => Some(output),
            Poll::Pending => None,
        })
    })
    .await
}

async fn configure(file: &mut File<'_>, direction: u8, edge: u8) -> Result<(), Kind> {
    let request = ConfigureAbi {
        version: ABI_VERSION,
        direction,
        edge,
        ..Default::default()
    };
    file.control(CONFIGURE, &request).await.map(drop)
}

async fn set(output: &mut File<'_>, level: u8) -> Result<(), Kind> {
    output.write(&[level]).await.map(drop)
}

/// Starts a read, drives `level` once the read waits, and returns the level
/// that the read gave.
async fn read_across(input: &mut File<'_>, output: &mut File<'_>, level: u8) -> Result<u8, Kind> {
    let mut buffer = [0xff];
    {
        let mut read = pin!(input.read(&mut buffer));
        if poll_once(read.as_mut()).await.is_some() {
            // The read did not wait.
            return Err(Kind::InvalidState);
        }
        set(output, level).await?;
        within(read.as_mut(), EDGE_TIMEOUT)
            .await
            .ok_or(Kind::TimedOut)??;
    }
    Ok(buffer[0])
}

/// A waiting read returns the level of the selected edge.
async fn check_edge(input: &mut File<'_>, output: &mut File<'_>, edge: u8) -> Result<(), Kind> {
    // The level that the awaited edge leads to.
    let target = u8::from(edge != FALLING);
    set(output, 1 - target).await?;
    configure(input, INPUT, edge).await?;
    if read_across(input, output, target).await? != target {
        return Err(Kind::InvalidData);
    }
    if edge == BOTH && read_across(input, output, 1 - target).await? != 1 - target {
        return Err(Kind::InvalidData);
    }
    Ok(())
}

/// A readiness wait ends at an edge, and the line reads as ready until a read
/// takes the event.
async fn check_poll(input: &mut File<'_>, output: &mut File<'_>) -> Result<(), Kind> {
    set(output, 0).await?;
    configure(input, INPUT, RISING).await?;
    let readiness = input.as_synchronous_file_mut().readiness();
    {
        let waiter = pin!(ReadinessWaiter::default());
        let mut ready = pin!(poll_fn(|context| {
            if let Err(error) = waiter.as_ref().register(context.waker()) {
                return Poll::Ready(Err(error));
            }
            match readiness.events(ReadyEvents::READ) {
                Ok((events, _)) if events.contains(ReadyEvents::READ) => Poll::Ready(Ok(())),
                Ok(_) => Poll::Pending,
                Err(error) => Poll::Ready(Err(error)),
            }
        }));
        if poll_once(ready.as_mut()).await.is_some() {
            return Err(Kind::InvalidState);
        }
        set(output, 1).await?;
        within(ready.as_mut(), EDGE_TIMEOUT)
            .await
            .ok_or(Kind::TimedOut)??;
    }
    let mut buffer = [0xff];
    within(pin!(input.read(&mut buffer)), EDGE_TIMEOUT)
        .await
        .ok_or(Kind::TimedOut)??;
    let (events, _) = readiness.events(ReadyEvents::READ)?;
    if buffer[0] != 1 || events.contains(ReadyEvents::READ) {
        return Err(Kind::InvalidData);
    }
    Ok(())
}

/// Two descriptors wait in `read`. The first edge ends one read and the second
/// edge ends the other one.
async fn check_two_readers(
    virtual_file_system: &VirtualFileSystem,
    input: &mut File<'_>,
    output: &mut File<'_>,
) -> Result<(), Kind> {
    set(output, 0).await?;
    configure(input, INPUT, RISING).await?;
    let mut duplicate = input.duplicate().await?;
    let (mut first_buffer, mut second_buffer) = ([0xff], [0xff]);
    let result = async {
        let mut first = pin!(input.read(&mut first_buffer));
        let mut second = pin!(duplicate.read(&mut second_buffer));
        if poll_once(first.as_mut()).await.is_some() || poll_once(second.as_mut()).await.is_some() {
            return Err(Kind::InvalidState);
        }
        set(output, 1).await?;
        // Only one of the two reads can take the event.
        let settle = Duration::from_millis(100);
        let first_done = within(first.as_mut(), settle).await.transpose()?.is_some();
        let second_done = within(second.as_mut(), settle).await.transpose()?.is_some();
        if first_done == second_done {
            return Err(Kind::InvalidData);
        }
        set(output, 0).await?;
        set(output, 1).await?;
        if second_done {
            within(first.as_mut(), EDGE_TIMEOUT)
                .await
                .ok_or(Kind::TimedOut)??;
        } else {
            within(second.as_mut(), EDGE_TIMEOUT)
                .await
                .ok_or(Kind::TimedOut)??;
        }
        Ok(())
    }
    .await;
    // The descriptor closes with its handle also after a failure.
    duplicate.close(virtual_file_system).await?;
    result
}

/// A released line can be configured again and detects edges.
async fn check_release(input: &mut File<'_>, output: &mut File<'_>) -> Result<(), Kind> {
    for _ in 0..3 {
        configure(input, INPUT, RISING).await?;
        input.control(RELEASE, &VERSION).await?;
    }
    check_edge(input, output, RISING).await
}

/// Reads the rising edges of a 10 kHz signal. Returns the number of reads and
/// the longest timer delay of the heartbeat task.
async fn check_fast(input: &mut File<'_>, pwm: &mut File<'_>) -> Result<(u32, Duration), Kind> {
    configure(input, INPUT, RISING).await?;
    pwm.control(
        SET_FREQUENCY,
        &PwmFrequencyAbi {
            version: device::pwm::ABI_VERSION,
            reserved: 0,
            frequency_hz: FAST_HZ,
        },
    )
    .await?;
    let duty = |permille| PwmDutyPermilleAbi {
        version: device::pwm::ABI_VERSION,
        permille,
    };
    pwm.control(SET_DUTY_PERMILLE, &duty(500)).await?;
    LONGEST_DELAY.store(0, Ordering::Relaxed);
    let end = now() + FAST_DURATION;
    let mut reads = 0;
    let mut buffer = [0];
    let result = loop {
        if now() >= end {
            break Ok(());
        }
        match within(pin!(input.read(&mut buffer)), EDGE_TIMEOUT).await {
            Some(Ok(_)) => reads += 1,
            Some(Err(error)) => break Err(error),
            None => break Err(Kind::TimedOut),
        }
    };
    let delay = Duration::from_micros(LONGEST_DELAY.load(Ordering::Relaxed).into());
    pwm.control(SET_DUTY_PERMILLE, &duty(0)).await?;
    result.map(|()| (reads, delay))
}

async fn open(
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &str,
) -> Result<File<'static>, Kind> {
    let flags = Flags::new(AccessFlags::READ_WRITE, None, None);
    File::open(virtual_file_system, task, path, flags)
        .await
        .map_err(|error| {
            log::error!("GPIO edge test: cannot open {path}: {error:?}");
            error
        })
}

async fn report(name: &str, result: Result<(), Kind>, passed: &mut u32) {
    task::sleep(LINE_SPACING).await;
    match result {
        Ok(()) => {
            *passed += 1;
            log::warning!("GPIO edge test: {name}: PASS");
        }
        Err(error) => log::error!("GPIO edge test: {name}: FAIL, {error:?}"),
    }
}

async fn run_checks(
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
) -> Result<(), Kind> {
    let mut output = open(virtual_file_system, task, "/devices/gpio/pin12").await?;
    let mut input = open(virtual_file_system, task, "/devices/gpio/pin13").await?;
    let mut fast_input = open(virtual_file_system, task, "/devices/gpio/pin10").await?;
    let mut pwm = open(virtual_file_system, task, "/devices/pwm/main").await?;
    configure(&mut output, OUTPUT, 0).await?;

    let mut passed = 0;
    for (name, edge) in [
        ("rising edge ends a waiting read", RISING),
        ("falling edge ends a waiting read", FALLING),
        ("both edges end a waiting read", BOTH),
    ] {
        let result = check_edge(&mut input, &mut output, edge).await;
        report(name, result, &mut passed).await;
    }
    let result = check_poll(&mut input, &mut output).await;
    report("poll reports the line readable", result, &mut passed).await;
    let result = check_two_readers(virtual_file_system, &mut input, &mut output).await;
    report("two waiting reads both wake", result, &mut passed).await;
    let result = check_release(&mut input, &mut output).await;
    report("a released line works again", result, &mut passed).await;

    let result = check_fast(&mut fast_input, &mut pwm).await;
    let result = result.and_then(|(reads, delay)| {
        log::warning!(
            "GPIO edge test: 10 kHz: {reads} reads in {FAST_DURATION:?}, longest timer delay {delay:?}"
        );
        // Enough reads show that the signal arrives. A short delay shows that
        // another task still runs.
        if reads >= 1_000 && delay <= Duration::from_millis(100) {
            Ok(())
        } else {
            Err(Kind::InvalidData)
        }
    });
    report("other tasks run with a 10 kHz signal", result, &mut passed).await;

    for line in [&mut input, &mut fast_input, &mut output] {
        line.control(RELEASE, &VERSION).await?;
    }
    task::sleep(LINE_SPACING).await;
    log::warning!("GPIO edge test: done, {passed} of 7 checks pass");
    Ok(())
}

/// Runs every check, logs the results and stops the heartbeat.
pub async fn run(virtual_file_system: &'static VirtualFileSystem, task: task::TaskIdentifier) {
    log::warning!(
        "GPIO edge test: starts in {START_DELAY:?}. Jumpers: J5 pin 5 to pin 6, J5 pin 4 to pin 3."
    );
    task::sleep(START_DELAY).await;
    if let Err(error) = run_checks(virtual_file_system, task).await {
        log::error!("GPIO edge test: stopped: {error:?}");
    }
    DONE.store(true, Ordering::Relaxed);
}
