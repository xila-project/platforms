extern crate std;
use super::*;
use core::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};
use std::vec::Vec;

struct Input<'a> {
    wire: &'a [u8],
    fragment: usize,
}
impl embedded_io::ErrorType for Input<'_> {
    type Error = Kind;
}
impl embedded_io_async::Read for Input<'_> {
    async fn read(&mut self, out: &mut [u8]) -> core::result::Result<usize, Self::Error> {
        let n = out.len().min(self.wire.len()).min(self.fragment);
        out[..n].copy_from_slice(&self.wire[..n]);
        self.wire = &self.wire[n..];
        Ok(n)
    }
}

fn replay(wire: &[u8], fragment: usize, read_size: usize) -> Result<Vec<u8>> {
    let mut context = ClientContext::new();
    let generation = context.exchange.begin().unwrap();
    let exchange = context.exchange.clone();
    let mut input = Input { wire, fragment };
    let producer = async {
        let mut buffer = exchange.take_buffer(generation).await.unwrap();
        let result = read_response(&mut input, &exchange, generation, &mut buffer, false).await;
        exchange.finish(generation, buffer, result).await;
    };
    let mut producer = pin!(producer);
    let mut cx = Context::from_waker(Waker::noop());
    let mut result = Vec::new();
    let mut out = std::vec![0; read_size];
    let mut done = false;
    for _ in 0..wire.len() * 4 + 100 {
        if !done {
            done = producer.as_mut().poll(&mut cx).is_ready();
        }
        match context.poll_read(&mut cx, &mut out) {
            Poll::Ready(Ok(0)) if done => return Ok(result),
            Poll::Ready(Ok(n)) => result.extend_from_slice(&out[..n]),
            Poll::Ready(Err(e)) => return Err(e),
            Poll::Pending => {}
        }
    }
    panic!("producer/reader stalled")
}

#[test]
fn fragmented_stream_and_small_reads() {
    let head = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    let wire = [head.as_slice(), b"5\r\nhello\r\n0\r\n\r\n"].concat();
    for fragment in 1..=wire.len() {
        assert_eq!(
            replay(&wire, fragment, 3).unwrap(),
            [head.as_slice(), b"hello"].concat()
        );
    }
}
#[test]
fn premature_eof_and_header_limit() {
    assert_eq!(
        replay(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\na", 10, 8),
        Err(Kind::InputOutput)
    );
    let wire = [
        b"HTTP/1.1 200 OK\r\nX: ".as_slice(),
        &std::vec![b'x'; RESPONSE_BUFFER_SIZE],
        b"\r\n\r\n",
    ]
    .concat();
    assert_eq!(replay(&wire, 10, 8), Err(Kind::FileTooLarge));
}
#[test]
fn a_transport_failure_keeps_its_kind() {
    struct Down;
    impl embedded_io::ErrorType for Down {
        type Error = Kind;
    }
    impl embedded_io_async::Read for Down {
        async fn read(&mut self, _: &mut [u8]) -> core::result::Result<usize, Self::Error> {
            Err(Kind::NetworkDown)
        }
    }
    let client = ClientContext::new();
    let generation = client.exchange.begin().unwrap();
    let result = task::block_on(async {
        let mut buffer = client.exchange.take_buffer(generation).await.unwrap();
        read_response(&mut Down, &client.exchange, generation, &mut buffer, false).await
    });
    assert_eq!(result, Err(Kind::NetworkDown));
}
#[test]
fn large_redirect_head_fits() {
    // Shape of a GitHub release download redirect: one ~4 KB header line and a
    // ~1 KB Location, about 5.5 KB in total.
    let head = [
        b"HTTP/1.1 302 Found\r\nContent-Security-Policy: ".as_slice(),
        &std::vec![b'p'; 3995],
        b"\r\nLocation: https://release-assets.example/",
        &std::vec![b'l'; 900],
        b"\r\nContent-Length: 0\r\n\r\n",
    ]
    .concat();
    assert!(head.len() > 5000 && head.len() < RESPONSE_BUFFER_SIZE);
    assert_eq!(replay(&head, 10, 8).unwrap(), head);
}

#[test]
fn close_retires_generation_and_wakes_producer() {
    let mut context = ClientContext::new();
    let old = context.exchange.begin().unwrap();
    task::block_on(context.exchange.close());
    assert_eq!(context.exchange.begin(), Err(Kind::ResourceBusy));
    task::block_on(context.exchange.finish(old, None, Err(Kind::InvalidState)));
    let new = context.exchange.begin().unwrap();
    assert_ne!(old, new);
    task::block_on(context.exchange.finish(old, None, Err(Kind::InputOutput)));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(context.poll_read(&mut cx, &mut [0; 8]).is_pending());
    task::block_on(context.exchange.close());
}

#[test]
fn producer_is_woken_by_drain_and_pending_reader_by_completion() {
    use std::sync::{
        Arc as StdArc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Count(AtomicUsize);
    impl std::task::Wake for Count {
        fn wake(self: StdArc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    let mut client = ClientContext::new();
    let generation = client.exchange.begin().unwrap();
    let wakes = StdArc::new(Count(AtomicUsize::new(0)));
    let waker = Waker::from(wakes.clone());
    let mut cx = Context::from_waker(&waker);
    assert!(client.poll_read(&mut cx, &mut [0; 8]).is_pending());
    task::block_on(
        client
            .exchange
            .finish(generation, None, Err(Kind::ResourceBusy)),
    );
    assert!(wakes.0.load(Ordering::Relaxed) > 0);
    assert_eq!(
        client.poll_read(&mut cx, &mut [0; 8]),
        Poll::Ready(Err(Kind::ResourceBusy))
    );
}

#[test]
fn contended_read_waits_for_the_exchange_lock() {
    use std::sync::{
        Arc as StdArc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Count(AtomicUsize);
    impl std::task::Wake for Count {
        fn wake(self: StdArc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    let mut client = ClientContext::new();
    let exchange = client.exchange.clone();
    let mut inner = exchange.inner.try_lock().unwrap();
    inner.buffer.as_mut().unwrap()[..4].copy_from_slice(b"body");
    inner.state = State::Ready;
    inner.end = 4;

    let wakes = StdArc::new(Count(AtomicUsize::new(0)));
    let waker = Waker::from(wakes.clone());
    let mut cx = Context::from_waker(&waker);
    let mut buffer = [0; 4];
    assert_eq!(client.poll_read(&mut cx, &mut buffer), Poll::Pending);
    assert_eq!(wakes.0.load(Ordering::Relaxed), 0);

    drop(inner);
    assert_eq!(wakes.0.load(Ordering::Relaxed), 1);
    assert_eq!(client.poll_read(&mut cx, &mut buffer), Poll::Ready(Ok(4)));
    assert_eq!(&buffer, b"body");
}

mod memory {
    use super::*;
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        cell::Cell,
        thread_local,
    };
    thread_local! { static COUNTERS: Cell<Option<(usize, usize)>> = const { Cell::new(None) }; }
    /// The watched block size, then the number of released blocks of this size
    /// that hold only zeros, and that hold other data.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Released {
        size: usize,
        cleared: usize,
        readable: usize,
    }
    thread_local! { static RELEASED: Cell<Option<Released>> = const { Cell::new(None) }; }
    struct Allocator;
    unsafe impl GlobalAlloc for Allocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let _ = COUNTERS.try_with(|c| {
                if let Some((live, peak)) = c.get() {
                    let live = live + layout.size();
                    c.set(Some((live, peak.max(live))));
                }
            });
            unsafe { System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            let _ = RELEASED.try_with(|released| {
                if let Some(mut value) = released.get()
                    && value.size == layout.size()
                {
                    // SAFETY: only the copy of a request has the watched size,
                    // and all its bytes are initialized.
                    let block = unsafe { core::slice::from_raw_parts(ptr, layout.size()) };
                    if block.iter().all(|byte| *byte == 0) {
                        value.cleared += 1;
                    } else {
                        value.readable += 1;
                    }
                    released.set(Some(value));
                }
            });
            let _ = COUNTERS.try_with(|c| {
                if let Some((live, peak)) = c.get() {
                    c.set(Some((live.saturating_sub(layout.size()), peak)));
                }
            });
            unsafe { System.dealloc(ptr, layout) }
        }
    }
    #[global_allocator]
    static ALLOCATOR: Allocator = Allocator;
    struct Generated {
        header: &'static [u8],
        remaining: usize,
    }
    impl embedded_io::ErrorType for Generated {
        type Error = Kind;
    }
    impl embedded_io_async::Read for Generated {
        async fn read(&mut self, out: &mut [u8]) -> core::result::Result<usize, Self::Error> {
            if !self.header.is_empty() {
                let n = self.header.len().min(out.len());
                out[..n].copy_from_slice(&self.header[..n]);
                self.header = &self.header[n..];
                return Ok(n);
            }
            let n = self.remaining.min(out.len());
            out[..n].fill(b'x');
            self.remaining -= n;
            Ok(n)
        }
    }
    fn download(size: usize) -> usize {
        COUNTERS.set(Some((0, 0)));
        let mut client = ClientContext::new();
        let generation = client.exchange.begin().unwrap();
        let exchange = client.exchange.clone();
        let mut input = Generated {
            header: b"HTTP/1.0 200 OK\r\n\r\n",
            remaining: size,
        };
        let producer = async {
            let mut storage = exchange.take_buffer(generation).await.unwrap();
            let result =
                read_response(&mut input, &exchange, generation, &mut storage, false).await;
            exchange.finish(generation, storage, result).await;
        };
        let mut producer = pin!(producer);
        let mut cx = Context::from_waker(Waker::noop());
        let mut bytes = 0;
        let mut done = false;
        let mut out = [0; 127];
        loop {
            if !done {
                done = producer.as_mut().poll(&mut cx).is_ready();
            }
            if let Poll::Ready(result) = client.poll_read(&mut cx, &mut out) {
                let n = result.unwrap();
                if n == 0 && done {
                    break;
                }
                bytes += n;
            }
        }
        assert_eq!(bytes, size + 19);
        COUNTERS.replace(None).unwrap().1
    }
    #[test]
    fn large_download_has_constant_peak_heap() {
        let small = download(4096);
        let large = download(4 * 1024 * 1024);
        assert_eq!(small, large);
        // One response buffer plus bookkeeping, whatever the body size.
        assert!(
            large < RESPONSE_BUFFER_SIZE + 1024,
            "exchange peak: {large}"
        );
        std::println!("HTTP exchange heap peak: {small} bytes (4 KiB and 4 MiB bodies)");
    }

    /// A size that no other block has while a test watches.
    const REQUEST_SIZE: usize = 1237;

    /// A request of `REQUEST_SIZE` bytes with a secret.
    fn request() -> Vec<u8> {
        let mut request =
            b"GET / HTTP/1.1\r\nHost: localhost\r\nAuthorization: secret\r\nX: ".to_vec();
        request.resize(REQUEST_SIZE - 4, b'x');
        request.extend_from_slice(b"\r\n\r\n");
        request
    }
    fn watch() {
        RELEASED.set(Some(Released {
            size: REQUEST_SIZE,
            cleared: 0,
            readable: 0,
        }));
    }
    #[track_caller]
    fn assert_one_cleared_copy() {
        assert_eq!(
            RELEASED.replace(None),
            Some(Released {
                size: REQUEST_SIZE,
                cleared: 1,
                readable: 0,
            })
        );
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Peer {
        Receives,
        Fails,
        Waits,
    }
    impl embedded_io::ErrorType for Peer {
        type Error = Kind;
    }
    impl embedded_io_async::Write for Peer {
        async fn write(&mut self, bytes: &[u8]) -> core::result::Result<usize, Self::Error> {
            match self {
                Peer::Receives => Ok(bytes.len()),
                Peer::Fails => Err(Kind::ConnectionReset),
                Peer::Waits => core::future::pending().await,
            }
        }
        async fn flush(&mut self) -> core::result::Result<(), Self::Error> {
            Ok(())
        }
    }

    #[test]
    fn a_request_is_overwritten_after_it_is_sent_or_stopped() {
        use crate::devices::http_common::{copy_request, send_request};
        let request = request();
        for (mut peer, expected) in [
            (Peer::Receives, Poll::Ready(Ok(()))),
            (Peer::Fails, Poll::Ready(Err(Kind::ConnectionReset))),
            (Peer::Waits, Poll::Pending),
        ] {
            watch();
            {
                let mut send = pin!(send_request(&mut peer, copy_request(&request)));
                let mut cx = Context::from_waker(Waker::noop());
                assert_eq!(send.as_mut().poll(&mut cx), expected);
            }
            assert_one_cleared_copy();
        }
    }
}

#[test]
fn ready_result_does_not_require_a_waiter_slot() {
    let mut client = ClientContext::new();
    let generation = client.exchange.begin().unwrap();
    let mut clones: Vec<_> = (0..16).map(|_| client.clone_context()).collect();
    let mut cx = Context::from_waker(Waker::noop());
    for clone in &mut clones {
        assert!(clone.poll_read(&mut cx, &mut [0; 8]).is_pending());
    }
    task::block_on(
        client
            .exchange
            .finish(generation, None, Err(Kind::InputOutput)),
    );
    assert_eq!(
        client.poll_read(&mut cx, &mut [0; 8]),
        Poll::Ready(Err(Kind::InputOutput))
    );
    for clone in &mut clones {
        clone.cancel_read();
    }
}

#[test]
fn cancelling_receive_or_publication_returns_the_same_buffer() {
    struct Pending;
    impl embedded_io::ErrorType for Pending {
        type Error = Kind;
    }
    impl embedded_io_async::Read for Pending {
        async fn read(&mut self, _: &mut [u8]) -> core::result::Result<usize, Self::Error> {
            core::future::pending().await
        }
    }
    fn cancel<R: embedded_io_async::Read<Error = Kind>>(mut input: R) {
        let client = ClientContext::new();
        let original = task::block_on(client.exchange.inner.lock())
            .buffer
            .as_ref()
            .unwrap()
            .as_ptr();
        let generation = client.exchange.begin().unwrap();
        let producer = async {
            let mut buffer = client.exchange.take_buffer(generation).await.unwrap();
            let result = match select(
                read_response(&mut input, &client.exchange, generation, &mut buffer, false),
                client.exchange.cancelled.wait(),
            )
            .await
            {
                Either::First(result) => result,
                Either::Second(()) => Err(Kind::InvalidState),
            };
            client.exchange.finish(generation, buffer, result).await;
        };
        let mut producer = pin!(producer);
        let mut cx = Context::from_waker(Waker::noop());
        assert!(producer.as_mut().poll(&mut cx).is_pending());
        task::block_on(client.exchange.close());
        assert!(producer.as_mut().poll(&mut cx).is_ready());
        assert_eq!(
            task::block_on(client.exchange.inner.lock())
                .buffer
                .as_ref()
                .unwrap()
                .as_ptr(),
            original
        );
        assert!(client.exchange.begin().is_ok());
    }
    cancel(Pending);
    cancel(Input {
        wire: b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nbody",
        fragment: 128,
    });
}

/// A clock for each test thread. It moves only when a test moves it.
pub(super) mod clock {
    use super::std;
    use core::{cell::Cell, future::poll_fn, task::Poll};
    use embassy_time::{Duration, Instant};

    std::thread_local! { static NOW: Cell<Instant> = const { Cell::new(Instant::from_ticks(0)) }; }

    pub fn now() -> Instant {
        NOW.get()
    }
    pub fn advance(duration: Duration) {
        NOW.set(now() + duration);
    }
    pub async fn wait_until(deadline: Instant) {
        poll_fn(|_| {
            if now() >= deadline {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }
}

/// A server that sends `first` at once, then `fragment` bytes in each `period`.
struct Paced<'a> {
    first: &'a [u8],
    rest: Input<'a>,
    period: Duration,
}
impl embedded_io::ErrorType for Paced<'_> {
    type Error = Kind;
}
impl embedded_io_async::Read for Paced<'_> {
    async fn read(&mut self, out: &mut [u8]) -> core::result::Result<usize, Self::Error> {
        if !self.first.is_empty() {
            let n = out.len().min(self.first.len());
            out[..n].copy_from_slice(&self.first[..n]);
            self.first = &self.first[n..];
            return Ok(n);
        }
        clock::wait_until(clock::now() + self.period).await;
        self.rest.read(out).await
    }
}

/// Run one exchange with a program that waits `pause` seconds after each read.
/// Return the number of bytes that the program got, and the elapsed seconds.
fn play(
    first: &[u8],
    rest: &[u8],
    fragment: usize,
    period: u64,
    pause: u64,
) -> (Result<usize>, u64) {
    let mut client = ClientContext::new();
    let generation = client.exchange.begin().unwrap();
    let exchange = client.exchange.clone();
    let mut input = Paced {
        first,
        rest: Input {
            wire: rest,
            fragment,
        },
        period: Duration::from_secs(period),
    };
    let producer = async {
        let mut buffer = exchange.take_buffer(generation).await.unwrap();
        let result = read_response(&mut input, &exchange, generation, &mut buffer, false).await;
        exchange.finish(generation, buffer, result).await;
    };
    let mut producer = pin!(producer);
    let mut cx = Context::from_waker(Waker::noop());
    let mut out = [0; RESPONSE_BUFFER_SIZE];
    let start = clock::now();
    let mut next_read = start;
    let mut received = 0;
    let mut done = false;
    let result = loop {
        if !done {
            done = producer.as_mut().poll(&mut cx).is_ready();
        }
        if clock::now() >= next_read {
            match client.poll_read(&mut cx, &mut out) {
                Poll::Ready(Ok(0)) => break Ok(received),
                Poll::Ready(Ok(n)) => {
                    received += n;
                    next_read = clock::now() + Duration::from_secs(pause);
                    continue;
                }
                Poll::Ready(Err(error)) => break Err(error),
                Poll::Pending => {}
            }
        }
        clock::advance(Duration::from_secs(1));
        assert!((clock::now() - start).as_secs() < 10_000, "no end");
    };
    (result, (clock::now() - start).as_secs())
}

const INTERIM: &[u8] = b"HTTP/1.1 102 Processing\r\n\r\n";
const EMPTY: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
const UNTIL_CLOSE: &[u8] = b"HTTP/1.1 200 OK\r\n\r\n";

/// The three framings of a body of `size` bytes: the head and the encoded body.
fn framings(size: usize) -> [(Vec<u8>, Vec<u8>); 3] {
    let body = std::vec![b'x'; size];
    let chunk = std::format!("{size:x}\r\n");
    [
        (
            std::format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n").into_bytes(),
            body.clone(),
        ),
        (
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
            [chunk.as_bytes(), &body, b"\r\n0\r\n\r\n"].concat(),
        ),
        (UNTIL_CLOSE.to_vec(), body),
    ]
}

#[test]
fn a_head_in_small_parts_stops() {
    assert_eq!(play(b"", EMPTY, 1, 14, 0), (Err(Kind::TimedOut), 30));
}
#[test]
fn interim_answers_use_the_time_of_the_head() {
    let interim = INTERIM.repeat(20);
    assert_eq!(
        play(b"", &interim, INTERIM.len(), 8, 0),
        (Err(Kind::TimedOut), 30)
    );
    let answer = [INTERIM, EMPTY].concat();
    assert_eq!(
        play(b"", &answer, INTERIM.len(), 5, 0),
        (Ok(EMPTY.len()), 15)
    );
}
#[test]
fn a_slow_body_passes() {
    // 1 MB at 2 KB each second needs more than 8 minutes.
    for (head, body) in framings(1024 * 1024) {
        let (result, seconds) = play(&head, &body, 2048, 1, 0);
        assert_eq!(result, Ok(head.len() + 1024 * 1024));
        assert!(seconds >= 512, "{seconds}");
    }
}
#[test]
fn a_body_below_the_lowest_speed_stops() {
    for (head, body) in framings(1024 * 1024) {
        // One byte in 14 seconds, then half of the lowest speed.
        let (result, seconds) = play(&head, &body, 1, 14, 0);
        assert_eq!(result, Err(Kind::TimedOut));
        assert!(seconds <= 31, "{seconds}");
        let (result, seconds) = play(&head, &body, 512, 1, 0);
        assert_eq!(result, Err(Kind::TimedOut));
        assert!((59..=62).contains(&seconds), "{seconds}");
    }
}
#[test]
fn a_silent_server_stops_after_the_limit_of_one_read() {
    assert_eq!(play(b"", EMPTY, 64, 20, 0), (Err(Kind::TimedOut), 15));
    assert_eq!(
        play(UNTIL_CLOSE, b"body", 64, 20, 0),
        (Err(Kind::TimedOut), 15)
    );
}
#[test]
fn the_time_of_the_program_does_not_count() {
    let size = 5 * RESPONSE_BUFFER_SIZE;
    for (head, body) in framings(size) {
        let (result, seconds) = play(&head, &body, RESPONSE_BUFFER_SIZE, 1, 60);
        assert_eq!(result, Ok(head.len() + size));
        assert!(seconds >= 300, "{seconds}");
        // A slow program does not give more time to a slow server.
        assert_eq!(play(&head, &body, 1, 14, 60).0, Err(Kind::TimedOut));
    }
}
#[test]
fn the_deadline_of_a_very_large_body_saturates() {
    let start = Instant::from_ticks(0);
    assert_eq!(
        extend(start, MINIMUM_BODY_SPEED as usize),
        Instant::from_secs(1)
    );
    assert_eq!(extend(Instant::MAX, RESPONSE_BUFFER_SIZE), Instant::MAX);
}
