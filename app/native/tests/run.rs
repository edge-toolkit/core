//! Runs the hub's WASI modules through the bridge, as the app does, both from Rust and over the C ABI.
#![cfg(test)]

use std::ffi::{CStr, CString, c_char};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use et_int_app_native::{
    Budget, MAX_LINE, RunError, Sink, Stop, Stream, budgeted, drain, et_app_string_free, et_app_wasi_free,
    et_app_wasi_run, et_app_wasi_stop, queued_size, read_lines, run,
};
use pretty_assertions::assert_eq;
use tokio::io::{AsyncBufRead, AsyncReadExt as _};
use wasmtime_wasi::cli::{AsyncStdoutStream, StdoutStream as _};

/// A hub address the runner rejects at once.
///
/// A module a real hub does not serve would instead be waited for, for the two minutes a hub that is still starting
/// is given.
const NOT_A_HUB: &str = "http://127.0.0.1:9/ws";

/// Each line the C callbacks below were handed.
static LINES: Mutex<Vec<(u8, String)>> = Mutex::new(Vec::new());

/// The outcome the C callback below was last handed, until a test takes it.
static OUTCOME: Mutex<Option<Outcome>> = Mutex::new(None);

/// How a run the C ABI started ended.
#[derive(Debug, Eq, PartialEq)]
enum Outcome {
    /// The module finished.
    Finished,
    /// It did not, for this reason.
    Failed(String),
}

/// Every line a [`collecting`] sink was handed.
type Kept = Arc<Mutex<Vec<(Stream, String)>>>;

/// The name the hub serves one of this project's modules under.
fn served(module: &str) -> String {
    format!("{}{module}", et_org::NPM_SCOPE)
}

/// A sink keeping every line it is handed, and the lines it kept.
fn collecting() -> (Sink, Kept) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&lines);
    (
        Arc::new(move |stream, line| kept.lock().unwrap().push((stream, line))),
        lines,
    )
}

/// Whether `lines` holds a line from `stream` containing `text`; any stream when `stream` is `None`.
fn said(lines: &Kept, stream: Option<Stream>, text: &str) -> bool {
    lines
        .lock()
        .unwrap()
        .iter()
        .any(|(from, line)| stream.is_none_or(|stream| *from == stream) && line.contains(text))
}

#[test]
fn a_module_runs_to_the_end_and_its_log_reaches_the_sink() {
    let server = et_ws_test_server::start();
    let (sink, lines) = collecting();

    run(&server.ws_url, &served("et-ws-wasi-data1"), "", &sink, &Stop::default()).unwrap();

    assert!(said(&lines, Some(Stream::Log), "workflow complete"));
}

#[test]
fn a_core_module_on_a_thread_of_its_own_logs_to_its_run() {
    let server = et_ws_test_server::start();
    let (sink, lines) = collecting();
    let ws_url = server.ws_url.clone();
    let storage = server.storage_dir.path().to_owned();
    let exchange = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(et_ws_test_server::math1::drive_math1_exchange(
                &ws_url,
                &storage,
                Duration::from_secs(90),
            ))
    });

    run(&server.ws_url, &served("et-ws-core-math1"), "", &sink, &Stop::default()).unwrap();
    let (weight, bias) = exchange.join().unwrap().unwrap();

    et_ws_test_server::math1::verify_math1_model(weight, bias).unwrap();
    assert!(said(
        &lines,
        Some(Stream::Log),
        "waiting for the math1-input pointer broadcast",
    ));
    assert!(said(&lines, Some(Stream::Log), "workflow complete"));
}

#[test]
fn a_module_runs_as_the_agent_it_is_given() {
    let server = et_ws_test_server::start();
    let (sink, _) = collecting();

    run(
        &server.ws_url,
        &served("et-ws-wasi-data1"),
        "app-tab-agent",
        &sink,
        &Stop::default(),
    )
    .unwrap();

    // wasi-data1 stores its file in its own agent's bucket.
    assert!(
        server
            .storage_dir
            .path()
            .join("app-tab-agent")
            .join("test_data.txt")
            .is_file()
    );
}

#[test]
fn a_twin_trains_on_what_a_sender_run_beside_it_sends() {
    let server = et_ws_test_server::start();
    let (twin_sink, twin_lines) = collecting();
    let (sender_sink, sender_lines) = collecting();

    let twin_url = server.ws_url.clone();
    let twin = std::thread::spawn(move || {
        run(
            &twin_url,
            &served("et-ws-wasi-math1"),
            "twin-agent",
            &twin_sink,
            &Stop::default(),
        )
    });
    run(
        &server.ws_url,
        &served("et-ws-wasi-math1-sender"),
        "sender-agent",
        &sender_sink,
        &Stop::default(),
    )
    .unwrap();
    twin.join().unwrap().unwrap();

    // Each run's log reaches its own sink and no other.
    assert!(said(&twin_lines, None, "stored the global model"));
    assert!(said(&sender_lines, None, "broadcasting the math1-input pointer"));
    assert!(!said(&twin_lines, None, "broadcasting the math1-input pointer"));
    assert!(!said(&sender_lines, None, "stored the global model"));
}

#[test]
fn a_hub_the_runner_cannot_use_is_an_error() {
    let (sink, _) = collecting();

    let error = run(NOT_A_HUB, &served("et-ws-wasi-data1"), "", &sink, &Stop::default())
        .unwrap_err()
        .to_string();

    assert!(error.contains(NOT_A_HUB), "{error}");
}

#[test]
fn a_twin_waiting_for_its_sender_stops_when_asked() {
    let server = et_ws_test_server::start();
    let (sink, lines) = collecting();
    let stop = Stop::default();

    let asked = stop.clone();
    let waiting = Arc::clone(&lines);
    let stopper = std::thread::spawn(move || {
        let deadline = Instant::now().checked_add(Duration::from_secs(120)).unwrap();
        while !said(&waiting, None, "waiting for the math1-input pointer") {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(50));
        }
        asked.stop();
    });
    let outcome = run(&server.ws_url, &served("et-ws-wasi-math1"), "lone-twin", &sink, &stop);
    stopper.join().unwrap();

    assert!(matches!(outcome, Err(RunError::Stopped)));
}

#[test]
fn a_stop_asked_before_the_run_starts_stops_it() {
    let (sink, _) = collecting();
    let stop = Stop::default();
    stop.stop();
    stop.stop();

    let outcome = run(NOT_A_HUB, "never-fetched", "", &sink, &stop);

    assert!(matches!(outcome, Err(RunError::Stopped)));
}

/// Every line [`read_lines`] hands over for `bytes`.
fn lines_of(bytes: &[u8]) -> Vec<String> {
    lines_read(bytes)
}

/// Every line [`read_lines`] hands over for `first` and then `second`, which reach it in reads of their own.
fn lines_of_reads(first: &[u8], second: &[u8]) -> Vec<String> {
    lines_read(first.chain(second))
}

/// Every line [`read_lines`] hands over for what `reader` reads.
fn lines_read(reader: impl AsyncBufRead + Unpin) -> Vec<String> {
    let kept = Mutex::new(Vec::new());
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(read_lines(reader, |line| kept.lock().unwrap().push(line)));
    kept.into_inner().unwrap()
}

#[test]
fn what_was_written_last_arrives_once_drained() {
    let kept = Mutex::new(Vec::new());
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let (guest, app) = tokio::io::duplex(64);
            let stream = AsyncStdoutStream::new(1024, guest);
            let mut writer = stream.p2_stream();
            let drained = stream.p2_stream();
            // As the store does when the guest returns: the guest's own writer goes, with nothing waited for.
            writer.write(Bytes::from_static(b"first\nlast\n")).unwrap();
            drop(writer);
            drop(stream);

            drain(drained).await.unwrap();
            read_lines(tokio::io::BufReader::new(app), |line| kept.lock().unwrap().push(line)).await;
        });

    assert_eq!(kept.into_inner().unwrap(), ["first", "last"]);
}

#[test]
fn lines_lose_their_endings_and_a_last_unended_line_still_arrives() {
    assert_eq!(lines_of(b"one\r\ntwo\n\nthree"), ["one", "two", "", "three"]);
    assert_eq!(lines_of(b""), Vec::<String>::new());
}

#[test]
fn bytes_that_are_not_utf8_do_not_end_the_output() {
    assert_eq!(lines_of(b"a\xffb\nafter\n"), ["a\u{fffd}b", "after"]);
}

#[test]
fn a_line_with_no_end_arrives_in_pieces_of_the_longest_line() {
    let long = vec![b'x'; MAX_LINE.checked_mul(2).unwrap().checked_add(3).unwrap()];

    let lines = lines_of(&long);

    let lengths: Vec<usize> = lines.iter().map(String::len).collect();
    assert_eq!(lengths, [MAX_LINE, MAX_LINE, 3]);
}

#[test]
fn a_line_of_exactly_the_longest_length_arrives_once() {
    let mut text = vec![b'x'; MAX_LINE];
    text.extend_from_slice(b"\nnext\r\n");
    text.extend(vec![b'y'; MAX_LINE]);
    text.extend_from_slice(b"\r\n");

    let lengths: Vec<usize> = lines_of(&text).iter().map(String::len).collect();

    assert_eq!(lengths, [MAX_LINE, 4, MAX_LINE]);
}

#[test]
fn a_line_ending_across_the_limit_is_dropped_however_it_is_read() {
    for length in [MAX_LINE.checked_sub(1).unwrap(), MAX_LINE] {
        let mut ended = vec![b'x'; length];
        ended.push(b'\r');
        let mut whole = ended.clone();
        whole.extend_from_slice(b"\nnext\n");

        let at_once: Vec<usize> = lines_of(&whole).iter().map(String::len).collect();
        let split: Vec<usize> = lines_of_reads(&ended, b"\nnext\n").iter().map(String::len).collect();

        assert_eq!(at_once, [length, 4]);
        assert_eq!(split, [length, 4]);
    }
}

#[test]
fn a_carriage_return_with_no_newline_after_a_cut_stays_in_the_text() {
    let mut first = vec![b'x'; MAX_LINE];
    first.push(b'\r');

    assert_eq!(lines_of_reads(&first, b"a\n").last().map(String::as_str), Some("\ra"));
}

#[test]
fn a_budget_holds_only_what_fits_until_it_is_released() {
    let budget = Budget::new(8);

    assert!(budget.reserve(5));
    assert!(!budget.reserve(4));
    budget.release(5);
    assert!(budget.reserve(8));
    budget.charge(4);
    budget.release(12);
    assert!(budget.reserve(8));
}

#[test]
fn a_budget_exchange_holds_the_new_size_in_place_of_the_old() {
    let budget = Budget::new(8);
    assert!(budget.reserve(6));

    budget.exchange(6, 3);

    assert!(budget.reserve(5));
    assert!(!budget.reserve(1));
    budget.exchange(16, 0);
    assert!(budget.reserve(8));
}

#[test]
fn lines_past_the_budget_are_dropped_and_counted_once_there_is_room() {
    static SMALL: Budget = Budget::new(queued_size("12345").saturating_add(queued_size("678")));
    let (collect, kept) = collecting();
    let sink = budgeted(&SMALL, move |stream, line| collect(stream, line));

    sink(Stream::Stdout, "12345".to_owned());
    sink(Stream::Stdout, "6789".to_owned());
    sink(Stream::Stderr, "lost".to_owned());
    SMALL.release(queued_size("12345"));
    sink(Stream::Stdout, "ab".to_owned());

    let lines: Vec<(Stream, String)> = kept.lock().unwrap().clone();
    assert_eq!(
        lines,
        [
            (Stream::Stdout, "12345".to_owned()),
            (Stream::Log, "lines dropped while the app caught up: 2".to_owned()),
            (Stream::Stdout, "ab".to_owned()),
        ],
    );
}

#[test]
fn empty_lines_count_against_the_budget() {
    static ONE_EMPTY_LINE: Budget = Budget::new(queued_size(""));
    let (collect, kept) = collecting();
    let sink = budgeted(&ONE_EMPTY_LINE, move |stream, line| collect(stream, line));

    sink(Stream::Stdout, String::default());
    sink(Stream::Stdout, String::default());

    assert_eq!(kept.lock().unwrap().len(), 1);
}

#[test]
fn bytes_that_are_not_utf8_arrive_within_the_limit_once_decoded() {
    let mut text = vec![0xff; MAX_LINE];
    text.push(b'\n');

    let lines = lines_of(&text);

    assert!(lines.iter().all(|line| line.len() <= MAX_LINE));
    assert_eq!(lines.concat(), "\u{fffd}".repeat(MAX_LINE));
}

#[test]
fn a_character_across_the_limit_is_not_split() {
    let mut text = vec![b'x'; MAX_LINE.checked_sub(1).unwrap()];
    text.extend_from_slice("\u{e9}\u{1f600}".as_bytes());

    let lines = lines_of(&text);

    assert_eq!(lines.first().map(String::len), Some(MAX_LINE.checked_sub(1).unwrap()));
    assert_eq!(lines.get(1).map(String::as_str), Some("\u{e9}\u{1f600}"));
    assert_eq!(lines.len(), 2);
}

/// Take a string a callback was handed, freeing it as the app does.
fn take(text: *mut c_char) -> String {
    // SAFETY: the bridge hands each callback a NUL-terminated string it made.
    #[expect(unsafe_code, reason = "reads a string the bridge handed over the C ABI")]
    let owned = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
    // SAFETY: the string was made by the bridge and is freed here, once.
    #[expect(unsafe_code, reason = "frees a string the bridge handed over the C ABI")]
    unsafe {
        et_app_string_free(text);
    }
    owned
}

#[expect(
    clippy::single_call_fn,
    reason = "a callback handed to the bridge, which calls it once a line"
)]
extern "C" fn on_line(stream: u8, line: *mut c_char) {
    let line = take(line);
    LINES.lock().unwrap().push((stream, line));
}

#[expect(
    clippy::single_call_fn,
    reason = "a callback handed to the bridge, which calls it once a run"
)]
extern "C" fn on_done(error: *mut c_char) {
    let outcome = if error.is_null() {
        Outcome::Finished
    } else {
        Outcome::Failed(take(error))
    };
    *OUTCOME.lock().unwrap() = Some(outcome);
}

/// Wait for the run the C ABI started to call `on_done`, and return what it said.
fn outcome() -> Outcome {
    let deadline = Instant::now().checked_add(Duration::from_secs(120)).unwrap();
    loop {
        let taken = OUTCOME.lock().unwrap().take();
        if let Some(outcome) = taken {
            return outcome;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Start a run over the C ABI, reporting to [`on_line`] and [`on_done`].
fn start(hub: &CStr, module: &CStr, agent: &CStr) -> *mut Stop {
    // SAFETY: every string is NUL-terminated and outlives the call, which copies them.
    #[expect(unsafe_code, reason = "drives the bridge over the C ABI the app binds")]
    unsafe {
        et_app_wasi_run(hub.as_ptr(), module.as_ptr(), agent.as_ptr(), on_line, on_done)
    }
}

/// Free `handle` over the C ABI, once its run is over.
fn free(handle: *mut Stop) {
    // SAFETY: `handle` is null or came from `et_app_wasi_run`, and is freed once.
    #[expect(unsafe_code, reason = "drives the bridge over the C ABI the app binds")]
    unsafe {
        et_app_wasi_free(handle);
    }
}

#[test]
fn the_c_abi_runs_a_module_and_reports_its_outcome() {
    let server = et_ws_test_server::start();
    let url = CString::new(server.ws_url.clone()).unwrap();
    let not_a_hub = CString::new(NOT_A_HUB).unwrap();
    let data1 = CString::new(served("et-ws-wasi-data1")).unwrap();

    let handle = start(&not_a_hub, &data1, c"");
    let Outcome::Failed(error) = outcome() else {
        panic!("a run against no hub finished")
    };
    assert!(error.contains(NOT_A_HUB));
    free(handle);

    // Stopping a live handle is what the app does when a tab closes.
    let math1 = CString::new(served("et-ws-wasi-math1")).unwrap();
    let handle = start(&url, &math1, c"c-abi-twin");
    // SAFETY: `handle` came from `et_app_wasi_run` and has not been freed.
    #[expect(unsafe_code, reason = "drives the bridge over the C ABI the app binds")]
    unsafe {
        et_app_wasi_stop(handle);
    }
    assert_eq!(outcome(), Outcome::Failed("the run was stopped".to_owned()));
    free(handle);
    free(std::ptr::null_mut());

    let handle = start(&url, &data1, c"c-abi-agent");
    assert_eq!(outcome(), Outcome::Finished);
    free(handle);
    let log = u8::from(Stream::Log);
    let completed = LINES
        .lock()
        .unwrap()
        .iter()
        .any(|(stream, line)| *stream == log && line.contains("workflow complete"));
    assert!(completed);
    assert!(
        server
            .storage_dir
            .path()
            .join("c-abi-agent")
            .join("test_data.txt")
            .is_file()
    );

    // SAFETY: null is the one pointer the bridge ignores.
    #[expect(unsafe_code, reason = "frees through the C ABI the app binds")]
    unsafe {
        et_app_string_free(std::ptr::null_mut());
    }
}
