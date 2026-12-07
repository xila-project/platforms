//! Improv serial service on the existing console runner.

use core::{
    cell::RefCell,
    future::poll_fn,
    mem::MaybeUninit,
    sync::atomic::{AtomicBool, Ordering},
    task::Poll,
};

use critical_section::Mutex;
use device::wifi::{
    WifiAuthentication, WifiClientConfiguration, WifiConnectionErrorKind, WifiConnectionState,
    WifiScanPhase,
};
use drivers_shared::improv::{Command, Error, Filter, Packet, State};
use embassy_futures::select::select;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use file_system::{AccessFlags, Kind as FileKind};
use io_error::{Kind, Result};
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

use super::{queue_terminal_input, with_output};
use crate::wifi::controller::StationControl;

const OPT_IN_PATH: &str = "/configuration/system/improv-serial";
const RADIO_TIMEOUT: Duration = Duration::from_secs(10);
const SCAN_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(45);
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const WIFI_SETTINGS: u8 = 1;
const DEVICE_INFORMATION: u8 = 3;
const WIFI_NETWORKS: u8 = 4;
static ENABLED: AtomicBool = AtomicBool::new(false);
const FRAME_TIMEOUT: Duration = Duration::from_secs(1);

struct Input {
    filter: Filter,
    deadline: Option<Instant>,
    command: MaybeUninit<Command>,
    command_pending: bool,
}

impl Input {
    fn expire(&mut self, now: Instant) {
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.filter.expire(|byte| {
                queue_terminal_input(&[byte]);
            });
            self.deadline = None;
        }
    }

    fn take_command(&mut self) -> Option<Command> {
        if !self.command_pending {
            return None;
        }
        // SAFETY: A pending slot contains an initialized command. The critical
        // section excludes readers and writers until the moved slot is wiped.
        let command = unsafe { self.command.assume_init_read() };
        let bytes = self.command.as_mut_ptr().cast::<u8>();
        for index in 0..size_of::<Command>() {
            // SAFETY: The slot is now uninitialized and index is within it.
            unsafe { bytes.add(index).write_volatile(0) };
        }
        self.command_pending = false;
        Some(command)
    }
}

static INPUT: Mutex<RefCell<Input>> = Mutex::new(RefCell::new(Input {
    filter: Filter::new(),
    deadline: None,
    command: MaybeUninit::uninit(),
    command_pending: false,
}));
static INPUT_CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

pub(crate) async fn initialize(file_system: &VirtualFileSystem, task: TaskIdentifier) {
    let Ok(mut file) = File::open(file_system, task, OPT_IN_PATH, AccessFlags::Read.into()).await
    else {
        return;
    };
    let allowed = file.get_statistics().await.is_ok_and(|statistics| {
        statistics.kind == FileKind::File
            && statistics.user.as_u16() == 0
            && statistics.permissions.get_group().is_empty()
            && statistics.permissions.get_others().is_empty()
    });
    let closed = file.close(file_system).await;
    ENABLED.store(allowed && closed.is_ok(), Ordering::Release);
}

pub(super) fn accept_input(bytes: &mut [u8]) -> bool {
    critical_section::with(|section| {
        let mut input = INPUT.borrow(section).borrow_mut();
        let now = Instant::now();
        input.expire(now);
        let was_idle = input.deadline.is_none();
        let Input {
            filter,
            command,
            command_pending,
            ..
        } = &mut *input;
        let mut overflow = false;
        let mut queued = false;
        for stored in bytes {
            let byte = *stored;
            // SAFETY: Clear the receive buffer before processing the next byte.
            unsafe { core::ptr::write_volatile(stored, 0) };
            filter.feed(
                byte,
                |text| overflow |= queue_terminal_input(&[text]),
                |incoming| {
                    if !*command_pending {
                        command.write(incoming);
                        *command_pending = true;
                        queued = true;
                    }
                },
            );
        }
        input.deadline = input.filter.in_progress().then(|| now + FRAME_TIMEOUT);
        if queued || (was_idle && input.deadline.is_some()) {
            INPUT_CHANGED.signal(());
        }
        overflow
    })
}

async fn next_command() -> Command {
    loop {
        let (command, deadline) = critical_section::with(|section| {
            let mut input = INPUT.borrow(section).borrow_mut();
            if input.deadline.is_some() {
                input.expire(Instant::now());
            }
            (input.take_command(), input.deadline)
        });
        if let Some(command) = command {
            return command;
        }
        if let Some(deadline) = deadline {
            select(INPUT_CHANGED.wait(), Timer::at(deadline)).await;
        } else {
            INPUT_CHANGED.wait().await;
        }
    }
}

pub(super) async fn run() -> ! {
    loop {
        match next_command().await {
            Command::Invalid => send(Packet::error(Error::Invalid)).await,
            Command::Unknown => send(Packet::error(Error::Unknown)).await,
            command => {
                send(Packet::error(Error::None)).await;
                match command {
                    Command::Configure(configuration) => {
                        send(Packet::state(State::Provisioning)).await;
                        if with_timeout(CONNECTION_TIMEOUT, configure(configuration))
                            .await
                            .is_ok_and(|result| result.is_ok())
                        {
                            send(Packet::state(State::Provisioned)).await;
                            send_result(WIFI_SETTINGS, &[]).await;
                        } else {
                            send(Packet::state(current_state())).await;
                            send(Packet::error(Error::UnableToConnect)).await;
                        }
                    }
                    Command::State => {
                        send(Packet::state(current_state())).await;
                        if StationControl::link_up() {
                            send(Packet::current_state_result()).await;
                        }
                    }
                    Command::Information => {
                        send_result(
                            DEVICE_INFORMATION,
                            &[
                                b"Xila",
                                env!("CARGO_PKG_VERSION").as_bytes(),
                                b"ESP32-S3",
                                b"Xila",
                            ],
                        )
                        .await;
                    }
                    Command::Scan => {
                        if scan().await.is_err() {
                            send(Packet::error(Error::UnableToConnect)).await;
                        }
                    }
                    Command::Invalid | Command::Unknown => unreachable!(),
                }
            }
        }
    }
}

fn current_state() -> State {
    if StationControl::link_up() {
        State::Provisioned
    } else {
        State::Ready
    }
}

async fn turn_radio_on() -> Result<()> {
    if !StationControl::radio_is_on() {
        StationControl::radio_on()?;
        with_timeout(RADIO_TIMEOUT, async {
            while !StationControl::radio_is_on() {
                Timer::after(POLL_INTERVAL).await;
            }
        })
        .await
        .map_err(|_| Kind::TimedOut)?;
    }
    Ok(())
}

async fn configure(configuration: WifiClientConfiguration) -> Result<()> {
    turn_radio_on().await?;
    if StationControl::link_up() {
        StationControl::disconnect()?;
        if settled_connection().await.0 != WifiConnectionState::DISCONNECTED {
            return Err(Kind::AlreadyConnected);
        }
    }
    StationControl::connect(configuration)?;
    let (state, error) = settled_connection().await;
    if state == WifiConnectionState::CONNECTED && error == WifiConnectionErrorKind::NONE {
        Ok(())
    } else {
        if state == WifiConnectionState::DISCONNECTED {
            // Stop the retry associated with this failed provisioning request.
            let _ = StationControl::disconnect();
        }
        Err(Kind::InputOutput)
    }
}

async fn settled_connection() -> (WifiConnectionState, WifiConnectionErrorKind) {
    loop {
        let (state, error, busy) = StationControl::connection();
        if !busy {
            return (state, error);
        }
        Timer::after(POLL_INTERVAL).await;
    }
}

async fn scan() -> Result<()> {
    turn_radio_on().await?;
    StationControl::scan()?;
    let (generation, count) = with_timeout(SCAN_TIMEOUT, async {
        loop {
            let (scan, count) = StationControl::scan_state();
            match scan.phase {
                WifiScanPhase::COMPLETED => return Ok((scan.generation, count)),
                WifiScanPhase::FAILED => return Err(Kind::InputOutput),
                _ => Timer::after(POLL_INTERVAL).await,
            }
        }
    })
    .await
    .map_err(|_| Kind::TimedOut)??;

    for index in 0..count {
        let Some(access_point) = StationControl::scan_result(generation, index) else {
            break;
        };
        let Ok(name) = access_point.ssid.as_bytes() else {
            continue;
        };
        if core::str::from_utf8(name).is_err() {
            continue;
        }
        let mut signal = SignalStrength::default();
        use core::fmt::Write;
        let _ = write!(signal, "{}", access_point.rssi);
        let secured: &[u8] = if access_point.authentication == WifiAuthentication::OPEN {
            b"NO"
        } else {
            b"YES"
        };
        send_result(
            WIFI_NETWORKS,
            &[name, &signal.bytes[..signal.length], secured],
        )
        .await;
    }
    send_result(WIFI_NETWORKS, &[]).await;
    Ok(())
}

#[derive(Default)]
struct SignalStrength {
    bytes: [u8; 6],
    length: usize,
}

impl core::fmt::Write for SignalStrength {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let end = self.length + text.len();
        self.bytes
            .get_mut(self.length..end)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}

async fn send_result(identifier: u8, entries: &[&[u8]]) {
    if let Some(packet) = Packet::result(identifier, entries) {
        send(packet).await;
    }
}

async fn send(packet: Packet) {
    poll_fn(|context| {
        with_output(|output| {
            let bytes = packet.as_bytes();
            let separator: &[u8] = if output.at_line_start { b"" } else { b"\r\n" };
            if output.queue.available_space() < separator.len() + bytes.len() {
                output.writers.register(context.waker());
                return Poll::Pending;
            }

            // Write the binary frame as one queue entry, without terminal line
            // translation or interleaved shell and log output.
            output.push(separator);
            output.push(bytes);
            output.runner.wake();
            Poll::Ready(())
        })
    })
    .await;
}
