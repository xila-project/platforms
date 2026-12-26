#![cfg(target_os = "linux")]

use drivers_std::uart::{Config, LinuxUart};
use peripherals::uart::{DataBits, Error, FlowControl, Parity, StopBits, UartControl};
use std::ffi::CStr;
use std::fs::File;
use std::io::{Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

struct FlagWaker(AtomicBool);
impl Wake for FlagWaker {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Release);
    }
}

fn read_termios(fd: libc::c_int) -> libc::termios {
    let mut settings = MaybeUninit::uninit();
    // SAFETY: `fd` is open and `settings` receives `termios`.
    assert_eq!(unsafe { libc::tcgetattr(fd, settings.as_mut_ptr()) }, 0);
    // SAFETY: `tcgetattr` succeeded.
    unsafe { settings.assume_init() }
}

fn termios_flags(
    settings: &libc::termios,
) -> (
    libc::tcflag_t,
    libc::tcflag_t,
    libc::tcflag_t,
    libc::tcflag_t,
) {
    (
        settings.c_cflag,
        settings.c_iflag,
        settings.c_oflag,
        settings.c_lflag,
    )
}

fn wait_for(flag: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !flag.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "waker was not signaled");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn pty_contract_round_trip_configure_flush_hangup_and_restore() {
    let (mut master, mut slave) = (-1, -1);
    let mut name = [0 as libc::c_char; 128];
    // SAFETY: Receives two descriptors and the NUL-terminated slave path.
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                name.as_mut_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        },
        0
    );
    // SAFETY: `openpty` succeeded and NUL-terminated `name`.
    let path = unsafe { CStr::from_ptr(name.as_ptr()) }
        .to_str()
        .unwrap()
        .to_owned();
    // SAFETY: `openpty` returned two new descriptors.
    let (mut master, slave) = unsafe { (File::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    let before = read_termios(slave.as_raw_fd());
    let woke = Arc::new(FlagWaker(AtomicBool::new(false)));
    let waker = Waker::from(Arc::clone(&woke));
    let mut cx = Context::from_waker(&waker);
    let mut buf = [0u8; 16];
    {
        let mut uart = LinuxUart::open(&path, Config::default()).unwrap();
        // A second open must fail with EBUSY for users without CAP_SYS_ADMIN.
        // SAFETY: `geteuid` has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            let err = LinuxUart::open(&path, Config::default()).err().unwrap();
            assert_eq!(err.raw_os_error(), Some(libc::EBUSY));
        }
        assert!(matches!(
            uart.poll_read(&mut cx, &mut []),
            Poll::Ready(Ok(0))
        ));
        assert!(uart.poll_read(&mut cx, &mut buf).is_pending());
        assert!(!woke.0.load(Ordering::Acquire));

        // 0x03 (VINTR) and 0xFF pass intact only when raw mode is active.
        let frame = [0x01, 0x03, 0x00, 0x00, 0x00, 0x02, 0xC4, 0x0B, 0xFF];
        master.write_all(&frame).unwrap();
        wait_for(&woke.0);
        assert!(matches!(
            uart.poll_read(&mut cx, &mut buf),
            Poll::Ready(Ok(9))
        ));
        assert_eq!(&buf[..9], &frame);
        assert!(matches!(
            uart.poll_write(&mut cx, &frame),
            Poll::Ready(Ok(9))
        ));
        master.read_exact(&mut buf[..9]).unwrap();
        assert_eq!(&buf[..9], &frame);

        let bad_baud = Config::new(
            0,
            DataBits::Eight,
            StopBits::One,
            Parity::None,
            FlowControl::None,
        );
        assert_eq!(uart.configure(bad_baud), Err(Error::UnsupportedBaudRate));
        assert_eq!(uart.config(), Config::default());

        let updated = Config::new(
            9600,
            DataBits::Eight,
            StopBits::Two,
            Parity::None,
            FlowControl::None,
        );
        uart.configure(updated).unwrap();
        assert_eq!(uart.config(), updated);
        let applied = read_termios(slave.as_raw_fd());
        assert_ne!(applied.c_cflag & libc::CSTOPB, 0);
        // SAFETY: `applied` is initialized.
        assert_eq!(unsafe { libc::cfgetospeed(&applied) }, libc::B9600);
        // SAFETY: `applied` is initialized.
        assert_eq!(unsafe { libc::cfgetispeed(&applied) }, libc::B9600);

        // Linux pseudo-terminals clear PARENB, so Parity::Even must fail and restore.
        let parity = Config::new(
            19200,
            DataBits::Eight,
            StopBits::One,
            Parity::Even,
            FlowControl::None,
        );
        assert_eq!(uart.configure(parity), Err(Error::UnsupportedParity));
        assert_eq!(uart.config(), updated);
        assert_eq!(
            termios_flags(&read_termios(slave.as_raw_fd())),
            termios_flags(&applied)
        );

        master.write_all(b"stale").unwrap();
        let mut pfd = libc::pollfd {
            fd: slave.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` points to one initialized `pollfd`.
        assert!(unsafe { libc::poll(&mut pfd, 1, 5_000) } > 0);
        uart.flush_rx().unwrap();
        assert!(uart.poll_read(&mut cx, &mut buf).is_pending());
    }
    assert_eq!(
        termios_flags(&read_termios(slave.as_raw_fd())),
        termios_flags(&before)
    );
    let mut uart = LinuxUart::open(&path, Config::default()).unwrap();
    drop(slave);
    woke.0.store(false, Ordering::Release);
    assert!(uart.poll_read(&mut cx, &mut buf).is_pending());
    drop(master);
    wait_for(&woke.0);
    assert!(matches!(
        uart.poll_read(&mut cx, &mut buf),
        Poll::Ready(Err(Error::Io))
    ));
}
