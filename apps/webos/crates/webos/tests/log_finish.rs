//! The TV's log keeps its last lines when the app leaves: a test of its own, since it takes this
//! process's stderr.

#![cfg(unix)]

use pley_core::device::scratch_dir;
use pley_webos::log;

#[test]
fn the_last_lines_reach_the_file_before_the_app_leaves() {
    let dir = scratch_dir("pley-log-finish").join("log");
    let path = log::start(&dir).expect("the log starts");
    // Straight to fd 2, as the TV's libraries print: the test harness captures `eprintln!`.
    for line in ["first line\n", "no window: SDL_CreateWindow failed\n"] {
        // SAFETY: a buffer of `line.len()` bytes, written to stderr.
        let written = unsafe { libc::write(libc::STDERR_FILENO, line.as_ptr().cast(), line.len()) };
        assert_eq!(written, line.len() as isize);
    }
    log::finish();
    let text = std::fs::read_to_string(&path).expect("the log file");
    assert!(text.starts_with("Pley log started "), "{text}");
    assert!(text.lines().nth(1).is_some_and(|l| l.ends_with("] first line")), "{text}");
    assert!(text.lines().nth(2).is_some_and(|l| l.ends_with("] no window: SDL_CreateWindow failed")), "{text}");
    // Finished, it is done: a second call and later lines change nothing.
    log::finish();
    assert_eq!(std::fs::read_to_string(&path).expect("the log file"), text);
}
