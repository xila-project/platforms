//! One allocation per opening, reused for response head and body. The worker
//! waits for readers to drain each publication before receiving more data.
use alloc::{boxed::Box, vec};
use core::{
    future::Future,
    pin::pin,
    task::{Context, Poll},
};
use embassy_futures::select::{Either, select};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex, signal::Signal};
use embassy_time::{Duration, Instant, TICK_HZ};
use io_error::{Kind, Result};
use portable_atomic_util::Arc;
use xila_http::framing::{BodyDecoder, parse_response_head};

/// Must hold a whole response head. GitHub release downloads answer with a
/// ~5.5 KB redirect head (a ~4 KB Content-Security-Policy line alone), which
/// package installation has to follow.
pub(super) const RESPONSE_BUFFER_SIZE: usize = 8192;
const MAX_HEADERS: usize = 32;
pub(super) const IO_TIMEOUT_SECONDS: u64 = 15;
/// Time for the complete head, with all interim answers, after the request is
/// sent. The head has a maximum size, thus a fixed time is correct.
const HEAD_TIME: Duration = Duration::from_secs(30);
/// Time for the body, before the time for its received bytes.
const BODY_TIME: Duration = Duration::from_secs(30);
/// Lowest average speed of a body, in bytes each second, with its framing. A
/// body at 2 KB each second is a legitimate download on a slow network, and this
/// limit is half of that speed. A complete HTTPS record of 16 KB must arrive in
/// `IO_TIMEOUT_SECONDS`, which already needs more than this speed (platforms#829).
const MINIMUM_BODY_SPEED: u64 = 1024;
// `extend` multiplies the size of one read with the clock rate.
const _: () = assert!((RESPONSE_BUFFER_SIZE as u64).checked_mul(TICK_HZ).is_some());
type Buffer = Box<[u8; RESPONSE_BUFFER_SIZE]>;

/// The clock of the time limits. The tests replace it with a clock that they
/// control.
#[cfg(not(test))]
mod clock {
    use embassy_time::{Instant, Timer};

    pub fn now() -> Instant {
        Instant::now()
    }
    pub fn wait_until(deadline: Instant) -> Timer {
        Timer::at(deadline)
    }
}
#[cfg(test)]
use tests::clock;

#[derive(Clone, Copy)]
enum State {
    Idle,
    Pending,
    Ready,
    Complete,
    Failed(Kind),
}
struct Inner {
    generation: u64,
    active: Option<u64>,
    state: State,
    buffer: Option<Buffer>,
    cursor: usize,
    end: usize,
}
pub(super) struct Exchange {
    inner: Mutex<CriticalSectionRawMutex, Inner>,
    waiters: file_system::WaitQueue<16>,
    consumed: Signal<CriticalSectionRawMutex, ()>,
    pub cancelled: Signal<CriticalSectionRawMutex, ()>,
}
pub(super) struct ClientContext {
    pub exchange: Arc<Exchange>,
    waiter: file_system::Waiter,
}
impl ClientContext {
    pub fn new() -> Self {
        Self {
            exchange: Arc::new(Exchange {
                inner: Mutex::new(Inner {
                    generation: 0,
                    active: None,
                    state: State::Idle,
                    buffer: Some(
                        vec![0; RESPONSE_BUFFER_SIZE]
                            .into_boxed_slice()
                            .try_into()
                            .ok()
                            .unwrap(),
                    ),
                    cursor: 0,
                    end: 0,
                }),
                waiters: file_system::WaitQueue::new(),
                consumed: Signal::new(),
                cancelled: Signal::new(),
            }),
            waiter: file_system::Waiter::new(),
        }
    }
    pub fn clone_context(&self) -> Self {
        Self {
            exchange: self.exchange.clone(),
            waiter: file_system::Waiter::new(),
        }
    }
    pub fn cancel_read(&mut self) {
        self.exchange.waiters.cancel(&mut self.waiter);
    }
    pub fn poll_read(&mut self, cx: &mut Context<'_>, buffer: &mut [u8]) -> Poll<Result<usize>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let mut inner = core::task::ready!(pin!(self.exchange.inner.lock()).poll(cx));
        let result = match inner.state {
            State::Idle => Ok(0),
            State::Pending => {
                // Register before releasing the lock so publication cannot race this read.
                self.exchange
                    .waiters
                    .register(&mut self.waiter, cx.waker())?;
                return Poll::Pending;
            }
            State::Failed(error) => {
                inner.state = State::Idle;
                Err(error)
            }
            State::Complete => {
                inner.state = State::Idle;
                Ok(0)
            }
            State::Ready => {
                let n = buffer.len().min(inner.end - inner.cursor);
                buffer[..n].copy_from_slice(
                    &inner.buffer.as_ref().unwrap()[inner.cursor..inner.cursor + n],
                );
                inner.cursor += n;
                if inner.cursor == inner.end {
                    inner.state = State::Pending;
                    self.exchange.consumed.signal(());
                }
                Ok(n)
            }
        };
        drop(inner);
        self.cancel_read();
        Poll::Ready(result)
    }
}
impl Exchange {
    pub fn begin(&self) -> Result<u64> {
        let mut inner = self.inner.try_lock().map_err(|_| Kind::WouldBlock)?;
        if inner.active.is_some()
            || !matches!(inner.state, State::Idle | State::Failed(_))
            || inner.buffer.is_none()
        {
            return Err(Kind::ResourceBusy);
        }
        inner.generation = inner.generation.wrapping_add(1);
        inner.state = State::Pending;
        inner.active = Some(inner.generation);
        self.cancelled.reset();
        self.consumed.reset();
        Ok(inner.generation)
    }
    pub async fn close(&self) {
        let mut inner = self.inner.lock().await;
        inner.generation = inner.generation.wrapping_add(1);
        inner.state = State::Idle;
        inner.cursor = 0;
        inner.end = 0;
        drop(inner);
        self.cancelled.signal(());
        self.consumed.signal(());
        self.waiters.wake_all();
    }
    pub async fn take_buffer(&self, generation: u64) -> Result<Option<Buffer>> {
        let mut inner = self.inner.lock().await;
        if inner.generation != generation {
            return Err(Kind::InvalidState);
        }
        Ok(inner.buffer.take())
    }
    pub async fn finish(&self, generation: u64, buffer: Option<Buffer>, result: Result<()>) {
        let mut inner = self.inner.lock().await;
        if inner.active != Some(generation) {
            return;
        }
        inner.active = None;
        if inner.buffer.is_none() {
            inner.buffer = buffer;
        }
        if inner.generation == generation {
            inner.state = match result {
                Ok(()) => State::Complete,
                Err(e) => State::Failed(e),
            };
        }
        drop(inner);
        self.waiters.wake_all();
    }
    async fn publish(
        &self,
        generation: u64,
        buffer: &mut Option<Buffer>,
        start: usize,
        end: usize,
    ) -> Result<()> {
        {
            let mut inner = self.inner.lock().await;
            if inner.generation != generation {
                return Err(Kind::InvalidState);
            }
            inner.buffer = buffer.take();
            inner.cursor = start;
            inner.end = end;
            inner.state = State::Ready;
        }
        self.waiters.wake_all();
        loop {
            self.consumed.wait().await;
            let mut inner = self.inner.lock().await;
            if inner.generation != generation {
                return Err(Kind::InvalidState);
            }
            if inner.cursor == inner.end {
                *buffer = inner.buffer.take();
                return Ok(());
            }
        }
    }
}

fn framing_error(error: xila_http::framing::Error) -> Kind {
    match error {
        xila_http::framing::Error::HeadersTooLarge => Kind::FileTooLarge,
        _ => Kind::InputOutput,
    }
}
/// Move the deadline of a body by the time that `received` bytes permit.
fn extend(deadline: Instant, received: usize) -> Instant {
    deadline.saturating_add(Duration::from_ticks(
        received as u64 * TICK_HZ / MINIMUM_BODY_SPEED,
    ))
}
/// Read until `deadline`, and for at most `IO_TIMEOUT_SECONDS`.
async fn receive<R: embedded_io_async::Read<Error = Kind>>(
    io: &mut R,
    buffer: &mut [u8],
    deadline: Instant,
) -> Result<usize> {
    let now = clock::now();
    // `select` prefers data to the timer. Without this check, a server that
    // always has data ready never reaches the deadline.
    if now >= deadline {
        return Err(Kind::TimedOut);
    }
    let read_deadline = now.saturating_add(Duration::from_secs(IO_TIMEOUT_SECONDS));
    match select(
        io.read(buffer),
        clock::wait_until(deadline.min(read_deadline)),
    )
    .await
    {
        Either::First(result) => result,
        Either::Second(_) => Err(Kind::TimedOut),
    }
}
pub(super) async fn read_response<R: embedded_io_async::Read<Error = Kind>>(
    io: &mut R,
    exchange: &Exchange,
    generation: u64,
    storage: &mut Option<Buffer>,
    head_request: bool,
) -> Result<()> {
    let mut filled = 0;
    let mut deadline = clock::now().saturating_add(HEAD_TIME);
    let (head, prefix) = loop {
        let buffer = storage.as_mut().ok_or(Kind::InvalidState)?;
        if let Some(head) = parse_response_head::<MAX_HEADERS>(&buffer[..filled], head_request)
            .map_err(framing_error)?
        {
            if (100..200).contains(&head.status) {
                buffer.copy_within(head.length..filled, 0);
                filled -= head.length;
                continue;
            }
            break (head, filled);
        }
        if filled == buffer.len() {
            return Err(Kind::FileTooLarge);
        }
        let n = receive(io, &mut buffer[filled..], deadline).await?;
        if n == 0 {
            return Err(Kind::InputOutput);
        }
        filled += n;
    };
    exchange
        .publish(generation, storage, 0, head.length)
        .await?;
    let mut decoder = BodyDecoder::new(head.body);
    let mut start = head.length;
    let mut end = prefix;
    deadline = extend(clock::now().saturating_add(BODY_TIME), end - start);
    while !decoder.is_complete() {
        let buffer = storage.as_mut().ok_or(Kind::InvalidState)?;
        if start == end {
            start = 0;
            end = receive(io, buffer.as_mut(), deadline).await?;
            if end == 0 {
                return decoder.finish().map_err(framing_error);
            }
            deadline = extend(deadline, end);
        }
        let n = decoder
            .decode(&mut buffer[start..end])
            .map_err(framing_error)?;
        if n != 0 {
            // The time that the program needs to read does not count.
            let published = clock::now();
            exchange
                .publish(generation, storage, start, start + n)
                .await?;
            deadline = deadline.saturating_add(clock::now().saturating_duration_since(published));
        }
        start = 0;
        end = 0;
    }
    Ok(())
}

#[cfg(test)]
#[path = "http_exchange_tests.rs"]
mod tests;
