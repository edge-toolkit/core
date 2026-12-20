//! The Edge Toolkit app's native side: runs a hub's WASI modules and hands each line they produce to the app.
//!
//! A module runs as it does under the command-line runner, with no interface of its own: the app only shows what it
//! says. Three streams reach the app -- the runner's log, which carries the guest's `wasi:logging` calls, and the
//! guest's standard output and error. Runs go on side by side, each as the agent it is given.
//!
//! The C ABI is what the app's Dart FFI binds: [`et_app_wasi_run`] starts a run on its own thread and calls back with
//! each line and, once, with the outcome; every string it hands over is freed by [`et_app_string_free`]. The handle it
//! returns stops the run through [`et_app_wasi_stop`] and is freed by [`et_app_wasi_free`].
#![cfg_attr(feature = "docs", doc = "## Feature flags")]
#![cfg_attr(feature = "docs", doc = document_features::document_features!())]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use et_ws_runner_common::config::WsConfig;
use et_ws_wasi_runner::{GuestStdio, RunnerError, run_module_with_stdio};
use thiserror::Error;
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _, BufReader, DuplexStream};
use tokio::sync::Notify;
use tokio::task::{JoinError, JoinHandle};
use tracing::subscriber::set_global_default;
use tracing::{Event, Instrument as _, Span, Subscriber, info_span};
use tracing_subscriber::Registry;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;
use wasmtime_wasi::cli::{AsyncStdoutStream, StdoutStream as _};
use wasmtime_wasi::p2::{OutputStream, StreamError};

/// Bytes a guest may write ahead of the app reading them before its writes wait.
const STDIO_BUFFER: usize = 64 * 1024;

/// The most bytes of output handed over as one line; a longer line arrives in pieces of this size.
///
/// Without it a guest writing with no newline would grow the line being gathered without end.
pub const MAX_LINE: usize = 16 * 1024;

/// The most bytes of output that may wait to reach the app, across every run.
pub const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;

/// What waits to reach the app, counted against [`OUTPUT_LIMIT`].
///
/// That is lines queued for the thread calling the app back, and strings handed to the app and not yet freed. The app
/// takes a line only when its own thread gets to it, so both have to count.
static OUTPUT: Budget = Budget::new(OUTPUT_LIMIT);

/// What a queued line holds besides its text: the queue entry that carries it.
const QUEUE_ENTRY: usize = size_of::<Delivery>();

thread_local! {
    /// The sink of the run this thread works for, which the runner's log on this thread goes to.
    ///
    /// `tracing` has one global subscriber, and runs go on side by side, so the log is routed by thread: every thread
    /// of a run's own runtime, the guest's fibers included, is that run's.
    static THREAD_SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };

    /// The sink of the run whose span the event being written on this thread happened in.
    ///
    /// [`RunRouter`] finds it before the event is formatted: it is how the log of a thread outside the run's runtime,
    /// such as the one a core module runs on, reaches its run.
    static EVENT_SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// Where a line came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
#[repr(u8)]
pub enum Stream {
    /// The runner's log, the guest's `wasi:logging` calls among it.
    Log = 0,
    /// The guest's standard output.
    Stdout = 1,
    /// The guest's standard error.
    Stderr = 2,
}

impl From<Stream> for u8 {
    /// The code the C ABI hands a [`LineCallback`] for `stream`.
    fn from(stream: Stream) -> Self {
        match stream {
            Stream::Log => 0,
            Stream::Stdout => 1,
            Stream::Stderr => 2,
        }
    }
}

/// Receives every line of a run.
pub type Sink = Arc<dyn Fn(Stream, String) + Send + Sync>;

/// Why a run did not finish.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum RunError {
    /// The runtime the run goes on could not be started.
    #[error("cannot start the run's runtime: {0}")]
    Runtime(#[from] io::Error),
    /// The runner could not reach the hub, fetch or instantiate the module, or the module returned an error.
    #[error(transparent)]
    Runner(#[from] RunnerError),
    /// A task reading the guest's output panicked.
    #[error("the guest's output could not be read: {0}")]
    Output(#[from] JoinError),
    /// What the guest wrote last could not be written out.
    #[error("the guest's last output could not be written: {0}")]
    Drain(#[from] StreamError),
    /// The run was stopped before the module was over.
    #[error("the run was stopped")]
    Stopped,
}

/// Stops a run before its module is over; every clone stops the same run.
#[derive(Clone, Default)]
pub struct Stop(Arc<StopState>);

/// Whether a [`Stop`] was asked for, and the run waiting to hear it.
#[derive(Default)]
struct StopState {
    asked: AtomicBool,
    heard: Notify,
}

impl Stop {
    /// Stop the run, now or as soon as it starts; asking again does nothing more.
    pub fn stop(&self) {
        self.0.asked.store(true, Ordering::SeqCst);
        self.0.heard.notify_waiters();
    }

    /// Completes once the run is asked to stop.
    async fn asked(&self) {
        loop {
            let heard = self.0.heard.notified();
            if self.0.asked.load(Ordering::SeqCst) {
                return;
            }
            heard.await;
        }
    }
}

/// Make `sink` the sink of the run the calling thread works for, or of none.
fn route_log(sink: Option<Sink>) {
    THREAD_SINK.with(|routed| *routed.borrow_mut() = sink);
}

/// Run `module` from the hub at `server_url` to the end as the agent `agent_id`, handing `sink` every line.
///
/// `stop` ends the run early.
///
/// An empty `agent_id` leaves the hub to assign a fresh one. Blocks the calling thread on a runtime of its own, whose
/// threads call `sink`; other runs may go on beside it.
///
/// # Errors
///
/// What stopped the module: the hub could not be reached or did not serve it, it failed to instantiate, it returned an
/// error, or `stop` was asked for.
pub fn run(server_url: &str, module: &str, agent_id: &str, sink: &Sink, stop: &Stop) -> Result<(), RunError> {
    install_log_subscriber();
    route_log(Some(Arc::clone(sink)));
    let outcome = run_routed(server_url, module, agent_id, sink, stop);
    route_log(None);
    outcome
}

/// Whether the coverage workflow asks, through `ET_TEST_COVERAGE`, for `/cov` to be lent to the guest.
#[cfg(feature = "coverage")]
#[expect(
    clippy::single_call_fn,
    reason = "the coverage build's half of a switch whose other half is a constant"
)]
fn coverage() -> bool {
    /// The one variable the coverage workflow sets for the runs it measures.
    #[derive(serde::Deserialize)]
    struct CoverageEnv {
        /// `ET_TEST_COVERAGE`, false when unset.
        #[serde(default)]
        et_test_coverage: bool,
    }
    #[expect(
        clippy::unwrap_used,
        reason = "an ET_TEST_COVERAGE that is not a bool is a misconfigured coverage run"
    )]
    serde_env::from_env::<CoverageEnv>().unwrap().et_test_coverage
}

/// Whether `/cov` is lent to the guest: never, outside a coverage build.
#[cfg(not(feature = "coverage"))]
#[expect(
    clippy::single_call_fn,
    reason = "the plain build's half of a switch the coverage build reads from its env"
)]
const fn coverage() -> bool {
    false
}

/// The body of [`run`], on a thread already routed to `sink`.
#[expect(
    clippy::single_call_fn,
    reason = "kept apart so run routes and unroutes the log around every way out"
)]
fn run_routed(server_url: &str, module: &str, agent_id: &str, sink: &Sink, stop: &Stop) -> Result<(), RunError> {
    let worker_sink = Arc::clone(sink);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .on_thread_start(move || route_log(Some(Arc::clone(&worker_sink))))
        .on_thread_stop(|| route_log(None))
        .build()?;
    // On the run's span, which the runner carries onto any thread of its own it runs the guest on.
    let whole_run = async {
        let (stdout, stdout_lines) = guest_stream(Stream::Stdout, sink);
        let (stderr, stderr_lines) = guest_stream(Stream::Stderr, sink);
        // A writer of each stream kept apart from the guest's store, which aborts the stream's writing as it drops:
        // these hold the stream open until what the guest wrote last has been written.
        let pending = [stdout.p2_stream(), stderr.p2_stream()];
        let mut hub = WsConfig::for_server(server_url);
        hub.agent_id = (!agent_id.is_empty()).then(|| agent_id.to_owned());
        let stdio = GuestStdio::Streams { stdout, stderr };
        // Stopping drops the module's future, and the store it owns with it, which ends the guest.
        let running = run_module_with_stdio(module, &hub, coverage(), BTreeMap::new(), stdio);
        // A stop asked for is heard before anything else the run does next, even its failing on its own.
        let outcome = tokio::select! {
            biased;
            () = stop.asked() => Err(RunError::Stopped),
            outcome = running => outcome.map_err(RunError::from),
        };
        // A failed module's last words are wanted most, so only a stopped run's are let go; failing to write them out
        // matters only when nothing else went wrong first.
        let stopped = matches!(outcome, Err(RunError::Stopped));
        for stream in pending {
            if !stopped {
                let drained = drain(stream).await;
                if outcome.is_ok() {
                    drained?;
                }
            }
        }
        // The streams' last writers are gone, so each reader stops at the end of what the guest wrote.
        for lines in [stdout_lines, stderr_lines] {
            lines.await?;
        }
        outcome
    }
    .instrument(run_span(sink));
    runtime.block_on(whole_run)
}

/// Wait until `stream` has written everything written to it, then let it go.
///
/// # Errors
///
/// The stream failed to write what it held.
pub async fn drain(mut stream: Box<dyn OutputStream>) -> Result<(), RunError> {
    stream.flush()?;
    let _room = stream.write_ready().await?;
    Ok(())
}

/// A stream for the guest to write `stream` to, and the task handing `sink` each line of it.
fn guest_stream(stream: Stream, sink: &Sink) -> (AsyncStdoutStream, JoinHandle<()>) {
    let (guest, app): (DuplexStream, DuplexStream) = tokio::io::duplex(STDIO_BUFFER);
    let sink = Arc::clone(sink);
    let lines = tokio::spawn(read_lines(BufReader::new(app), move |line| sink(stream, line)));
    (AsyncStdoutStream::new(STDIO_BUFFER, guest), lines)
}

/// Hand `line` each line `reader` holds until it ends or fails, without its line ending.
///
/// A line longer than [`MAX_LINE`] is handed over in pieces of at most that many bytes, cut between characters, and
/// bytes that are not UTF-8 become U+FFFD, so neither a guest that never writes a newline nor one that writes binary
/// can stop the rest arriving.
pub async fn read_lines<R, L>(mut reader: R, line: L)
where
    R: AsyncBufRead + Unpin,
    L: Fn(String),
{
    let mut gathered = Vec::new();
    // Whether the last piece handed over was cut at the limit, so a line ending straight after it ends that line
    // rather than handing over an empty one. Until that is known, `gathered` holds nothing, or a `\r` that may begin
    // the ending.
    let mut cut = false;
    while let Ok(available) = reader.fill_buf().await
        && !available.is_empty()
    {
        if cut {
            match (gathered.as_slice(), available) {
                ([] | [b'\r'], [b'\n', ..]) => {
                    gathered.clear();
                    reader.consume(1);
                    cut = false;
                    continue;
                }
                ([], [b'\r', b'\n', ..]) => {
                    reader.consume(2);
                    cut = false;
                    continue;
                }
                // A `\r` the read ends on: whether a `\n` follows is for the next read to say.
                ([], [b'\r']) => {
                    gathered.push(b'\r');
                    reader.consume(1);
                    continue;
                }
                _ => cut = false,
            }
        }
        let room = MAX_LINE.saturating_sub(gathered.len());
        let window = available.get(..room.min(available.len())).unwrap_or(available);
        let newline = window.iter().position(|&byte| byte == b'\n');
        let taken = newline.map_or(window.len(), |end| end.saturating_add(1));
        gathered.extend_from_slice(available.get(..taken).unwrap_or_default());
        reader.consume(taken);
        if newline.is_some() {
            hand_over(finish_line(&mut gathered), &line);
        } else if gathered.len() >= MAX_LINE {
            let mut rest = gathered.split_off(char_boundary(&gathered));
            // A `\r` the piece would end on may begin the line's ending, so it waits for the byte after it.
            if rest.is_empty() && gathered.last() == Some(&b'\r') {
                rest.extend(gathered.pop());
            }
            hand_over(finish_line(&mut gathered), &line);
            gathered = rest;
            cut = true;
        } else {
            // A line still being written: the rest of it is read next time round.
        }
    }
    if !gathered.is_empty() {
        hand_over(finish_line(&mut gathered), &line);
    }
}

/// Hand `line` the decoded `text` in pieces of at most [`MAX_LINE`] bytes, cut between characters.
///
/// The bytes were cut to the limit before decoding, but each byte that is not UTF-8 decodes to a three-byte U+FFFD, so
/// the text can come out at up to three times their length.
fn hand_over<L>(text: String, line: &L)
where
    L: Fn(String),
{
    if text.len() <= MAX_LINE {
        line(text);
        return;
    }
    let mut rest = text.as_str();
    while let Some((piece, after)) = rest.split_at_checked(rest.floor_char_boundary(MAX_LINE))
        && !piece.is_empty()
    {
        line(piece.to_owned());
        rest = after;
    }
}

/// Where the last whole character in `bytes` ends: before the bytes that only begin one, or at the end.
#[expect(
    clippy::single_call_fn,
    reason = "a step of read_lines kept apart: it is the one UTF-8 rule there"
)]
fn char_boundary(bytes: &[u8]) -> usize {
    for (back, &byte) in bytes.iter().rev().take(4).enumerate() {
        // A continuation byte belongs to a character that starts further back.
        if byte & 0xC0 == 0x80 {
            continue;
        }
        let width = match byte.leading_ones() {
            2 => 2,
            3 => 3,
            4 => 4,
            _ => 1,
        };
        let held = back.saturating_add(1);
        return if width > held {
            bytes.len().saturating_sub(held)
        } else {
            bytes.len()
        };
    }
    bytes.len()
}

/// The text of the line `gathered` holds, its `\n` or `\r\n` ending dropped, leaving `gathered` empty.
fn finish_line(gathered: &mut Vec<u8>) -> String {
    let ending = match gathered.as_slice() {
        [.., b'\r', b'\n'] => 2,
        [.., b'\n'] => 1,
        _ => 0,
    };
    gathered.truncate(gathered.len().saturating_sub(ending));
    let text = String::from_utf8_lossy(gathered).into_owned();
    gathered.clear();
    text
}

/// Routes `tracing` to the sink of each run, by its span or its thread, once per process.
///
/// A process that already has a subscriber keeps it.
#[expect(
    clippy::single_call_fn,
    reason = "a step of run kept apart: it is what makes the log routable at all"
)]
fn install_log_subscriber() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        let format = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_target(false)
            .without_time()
            .with_writer(LogWriter);
        // The router comes before the formatter, so the event's sink is known by the time its line is written.
        let subscriber = tracing_subscriber::registry()
            .with(LevelFilter::INFO)
            .with(RunRouter)
            .with(format);
        drop(set_global_default(subscriber));
    });
}

/// A run's sink, kept on the span the run goes on in, so its log is found wherever that span is entered.
struct RunSink(Sink);

/// Finds the run an event belongs to from the [`RunSink`] on one of its spans, for [`LogLine`] to hand it to.
struct RunRouter;

impl<S> Layer<S> for RunRouter
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
{
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let sink = ctx.event_scope(event).and_then(|mut scope| {
            scope.find_map(|span| span.extensions().get::<RunSink>().map(|run| Arc::clone(&run.0)))
        });
        EVENT_SINK.with(|routed| *routed.borrow_mut() = sink);
    }
}

/// A span for a run to go on in, carrying `sink` for [`RunRouter`] to find.
///
/// Under a subscriber other than the one [`install_log_subscriber`] installs, the span carries nothing, and the run's
/// log goes by thread alone.
#[expect(
    clippy::single_call_fn,
    reason = "a step of run_routed kept apart: it is the one place a sink is put on a span"
)]
fn run_span(sink: &Sink) -> Span {
    let span = info_span!("app_run");
    let _carried = span.with_subscriber(|(id, dispatch)| {
        if let Some(registry) = dispatch.downcast_ref::<Registry>()
            && let Some(entry) = registry.span(id)
        {
            entry.extensions_mut().insert(RunSink(Arc::clone(sink)));
        }
    });
    span
}

/// Writes each formatted log event, as lines, to the run it belongs to.
///
/// That is the sink of the run whose span it happened in or, failing that, the [`THREAD_SINK`] of the thread it
/// happened on.
#[derive(Clone, Copy)]
struct LogWriter;

impl<'writer> MakeWriter<'writer> for LogWriter {
    type Writer = LogLine;

    fn make_writer(&'writer self) -> Self::Writer {
        LogLine(Vec::new())
    }
}

/// One formatted event, handed over when the formatter is done with it.
struct LogLine(Vec<u8>);

impl io::Write for LogLine {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for LogLine {
    fn drop(&mut self) {
        let sink = EVENT_SINK
            .with(|routed| routed.borrow_mut().take())
            .or_else(|| THREAD_SINK.with(|routed| routed.borrow().clone()));
        if let Some(sink) = sink {
            for line in String::from_utf8_lossy(&self.0).lines() {
                hand_over(line.to_owned(), &|piece| sink(Stream::Log, piece));
            }
        }
    }
}

/// Called with each line of a run.
///
/// It is handed the line's [`Stream`] as a `u8`, and the line, which the callee frees with [`et_app_string_free`].
pub type LineCallback = extern "C" fn(stream: u8, line: *mut c_char);

/// Called once a run is over.
///
/// It is handed null when the module finished, otherwise why it did not, which the callee frees with
/// [`et_app_string_free`].
pub type DoneCallback = extern "C" fn(error: *mut c_char);

/// A string for the app to own, counted against [`OUTPUT`] until it is freed.
///
/// It is counted in place of the `held` bytes counted for `text` before. A NUL inside `text` is dropped, since C
/// cannot carry one.
fn to_c(text: &str, held: usize) -> *mut c_char {
    let owned = CString::new(text.replace('\0', "")).unwrap_or_default();
    OUTPUT.exchange(held, owned.as_bytes_with_nul().len());
    owned.into_raw()
}

/// Bytes that may be held at once, and how many are.
pub struct Budget {
    /// The most bytes [`Budget::reserve`] lets be held.
    limit: usize,
    /// The bytes held now.
    used: AtomicUsize,
}

impl Budget {
    /// A budget of `limit` bytes, none of them held.
    #[must_use]
    pub const fn new(limit: usize) -> Self {
        Self {
            limit,
            used: AtomicUsize::new(0),
        }
    }

    /// Hold `size` more bytes if they fit within the limit, and say whether they did.
    pub fn reserve(&self, size: usize) -> bool {
        self.used
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |used| {
                used.checked_add(size).filter(|&total| total <= self.limit)
            })
            .is_ok()
    }

    /// Hold `size` more bytes whether or not they fit, for what has to reach the app regardless.
    pub fn charge(&self, size: usize) {
        let _before = self
            .used
            .update(Ordering::SeqCst, Ordering::SeqCst, |used| used.saturating_add(size));
    }

    /// Let go of `size` bytes held before.
    pub fn release(&self, size: usize) {
        let _before = self
            .used
            .update(Ordering::SeqCst, Ordering::SeqCst, |used| used.saturating_sub(size));
    }

    /// Hold `size` bytes in place of `held` bytes held before, in one step, so nothing else sees both held or neither.
    pub fn exchange(&self, held: usize, size: usize) {
        let _before = self.used.update(Ordering::SeqCst, Ordering::SeqCst, |used| {
            used.saturating_sub(held).saturating_add(size)
        });
    }
}

/// The bytes a queued `line` holds: its text and the queue entry carrying it, so even an empty line costs something.
#[must_use]
pub const fn queued_size(line: &str) -> usize {
    line.len().saturating_add(QUEUE_ENTRY)
}

/// A sink handing `send` each line `budget` has room for.
///
/// Each line's [`queued_size`] is held in `budget` until the receiver releases it.
/// A line with no room is dropped, and the next line that fits is preceded by a log line counting what was lost, so a
/// guest writing faster than the app reads cannot hold memory without limit.
pub fn budgeted<F>(budget: &'static Budget, send: F) -> Sink
where
    F: Fn(Stream, String) + Send + Sync + 'static,
{
    let dropped = AtomicUsize::new(0);
    Arc::new(move |stream, line| {
        if !budget.reserve(queued_size(&line)) {
            let _before = dropped.fetch_add(1, Ordering::SeqCst);
            return;
        }
        let missed = dropped.swap(0, Ordering::SeqCst);
        if missed > 0 {
            let note = format!("lines dropped while the app caught up: {missed}");
            budget.charge(queued_size(&note));
            send(Stream::Log, note);
        }
        send(stream, line);
    })
}

/// What a run hands the thread calling the app back.
enum Delivery {
    /// A line it produced.
    Line(Stream, String),
    /// Its outcome; nothing follows it.
    Done(Result<(), RunError>),
}

/// Run `module` from the hub at `server_url` as the agent `agent_id` on a thread of its own.
///
/// Returns at once with the run's handle, and calls `on_line` with each line the module produces and `on_done` once it
/// is over. An empty `agent_id` leaves the hub to assign a fresh one. The callbacks are called from one more thread of
/// its own, in order, every line before the outcome: never from the run's threads, where a guest's small stack may be
/// all there is to call on.
///
/// The handle stops the run through [`et_app_wasi_stop`], and the caller frees it with [`et_app_wasi_free`], once,
/// whenever it no longer needs to stop the run.
///
/// # Safety
///
/// `server_url`, `module` and `agent_id` must each point at a NUL-terminated string, read before this returns.
#[expect(
    unsafe_code,
    reason = "the C ABI the app's Dart FFI binds: it reads C strings and must not be mangled"
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn et_app_wasi_run(
    server_url: *const c_char,
    module: *const c_char,
    agent_id: *const c_char,
    on_line: LineCallback,
    on_done: DoneCallback,
) -> *mut Stop {
    // SAFETY: the caller passes a NUL-terminated string, copied here before returning.
    let server_url = unsafe { CStr::from_ptr(server_url) }.to_string_lossy().into_owned();
    // SAFETY: as for `server_url`.
    let module = unsafe { CStr::from_ptr(module) }.to_string_lossy().into_owned();
    // SAFETY: as for `server_url`.
    let agent_id = unsafe { CStr::from_ptr(agent_id) }.to_string_lossy().into_owned();
    let (events, received) = mpsc::channel::<Delivery>();
    let _forwarder = std::thread::spawn(move || {
        for event in received {
            match event {
                Delivery::Line(stream, line) => {
                    // No longer queued; the string made from it is counted in its place until the app frees it.
                    on_line(stream.into(), to_c(&line, queued_size(&line)));
                }
                Delivery::Done(outcome) => {
                    on_done(
                        outcome
                            .err()
                            .map_or(std::ptr::null_mut(), |error| to_c(&error.to_string(), 0)),
                    );
                    break;
                }
            }
        }
    });
    let lines = events.clone();
    // A send fails only once the forwarding thread is gone, and then the line has nowhere to go, nor anything to hold.
    let sink = budgeted(&OUTPUT, move |stream, line| {
        if let Err(mpsc::SendError(Delivery::Line(_, unsent))) = lines.send(Delivery::Line(stream, line)) {
            OUTPUT.release(queued_size(&unsent));
        }
    });
    let stop = Stop::default();
    let runner_stop = stop.clone();
    let _runner = std::thread::spawn(move || {
        let _gone = events.send(Delivery::Done(run(
            &server_url,
            &module,
            &agent_id,
            &sink,
            &runner_stop,
        )));
    });
    Box::into_raw(Box::new(stop))
}

/// Stop the run `handle` came from, if it is not already over.
///
/// # Safety
///
/// `handle` must be one [`et_app_wasi_run`] returned, not yet freed.
#[expect(
    unsafe_code,
    reason = "the C ABI the app's Dart FFI binds: it reads a handle and must not be mangled"
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn et_app_wasi_stop(handle: *const Stop) {
    // SAFETY: the caller hands back a live handle `et_app_wasi_run` made.
    if let Some(stop) = unsafe { handle.as_ref() } {
        stop.stop();
    }
}

/// Free a run's handle; the run goes on, or ends, as it would have.
///
/// # Safety
///
/// `handle` must be one [`et_app_wasi_run`] returned, freed once; null is ignored.
#[expect(
    unsafe_code,
    reason = "the C ABI the app's Dart FFI binds: it frees a handle and must not be mangled"
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn et_app_wasi_free(handle: *mut Stop) {
    if !handle.is_null() {
        // SAFETY: the caller hands back a handle `et_app_wasi_run` made with `Box::into_raw`, once.
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// Free a string a callback handed the app.
///
/// # Safety
///
/// `text` must be a string a [`LineCallback`] or [`DoneCallback`] was given, freed once; null is ignored.
#[expect(
    unsafe_code,
    reason = "the C ABI the app's Dart FFI binds: it frees a C string and must not be mangled"
)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn et_app_string_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: the caller hands back a string `to_c` made with `CString::into_raw`, once.
        let owned = unsafe { CString::from_raw(text) };
        OUTPUT.release(owned.as_bytes_with_nul().len());
        drop(owned);
    }
}
