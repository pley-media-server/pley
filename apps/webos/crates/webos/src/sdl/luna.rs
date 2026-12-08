//! What LG's SDL asks the TV's services as it starts, kept from waiting for
//! good.
//!
//! LG's SDL (2.0.14, webOS 7 and later) calls the TV's services through
//! function pointers it exports, `HELPER_HLunaServiceCall` and
//! `HELPER_HLunaServiceMessage`, which `LoadWEBOSBASELibrary` fills from
//! `libhelpers.so.2` once, and which `SDL_Init` leaves alone when they're
//! already filled. So the app fills them first and puts its own functions in
//! between. Until the window is open, each call SDL makes and each answer it
//! reads goes to the log.
//!
//! On its way to the window SDL waits, without a limit, for three answers:
//!
//! - The application manager's about the app (`getAppInfo`), inside
//!   `SDL_Init`, before it registers the app. Any answer ends the wait (webOS
//!   11 turns the call down, and SDL registers the app the older way), but on
//!   a newly set up 2026 set none came for the TV's first minutes, and the app
//!   stayed on its launch picture.
//! - The panel's resolution, after the window is made. Any answer ends it.
//! - The panel's size in inches (`com.webos.service.config/getConfigs`,
//!   `tv.model.moduleInchType`), inside `SDL_Init`. Only a successful answer
//!   ends it, and SDL only works out the screen's DPI from it, which the app
//!   never reads.
//!
//! So the first two go to the TV with the app's own reply in SDL's place: if
//! the TV hasn't answered in [`WAIT`], SDL is told the call was turned down,
//! as webOS 11 answers both, and an answer that comes later is dropped. The
//! third is left out: the call fails at once, and SDL goes on as it does when
//! the services can't be reached.
//!
//! An SDL without the pointers (webOS 4 to 6), or with pointers that hold
//! something other than libhelpers' own functions, is left alone.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use crate::dl::Lib;

/// How long SDL is kept waiting for an answer it would wait for without a
/// limit: the TV answers in a few milliseconds.
pub(crate) const WAIT: Duration = Duration::from_secs(3);

/// libhelpers' `HLunaServiceCall(uri, payload, context)`: 0 when the call is
/// made, and the context's callback gets the reply; anything else, and the
/// caller frees the context.
type Call = unsafe extern "C" fn(*const c_char, *const c_char, *mut c_void) -> c_int;
/// libhelpers' `HLunaServiceMessage(message)`: a reply's text.
type Message = unsafe extern "C" fn(*mut c_void) -> *const c_char;
/// A reply's callback, `(handle, message, context)`, as luna-service2 calls it.
type Callback = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> c_int;

static CALL: AtomicUsize = AtomicUsize::new(0);
static MESSAGE: AtomicUsize = AtomicUsize::new(0);
/// Until the window is open, calls and answers go to the log.
static STARTING: AtomicBool = AtomicBool::new(true);

/// The longest call or answer the log keeps.
const LOGGED: usize = 400;

/// What SDL is told when the TV doesn't answer in [`WAIT`].
const NO_ANSWER: &CStr = c"{\"returnValue\":false,\"errorCode\":-1,\"errorText\":\"No answer\"}";
/// The message SDL is handed with [`NO_ANSWER`]: an address that is no
/// luna-service2 message, which only [`message`] reads.
static NO_ANSWER_MESSAGE: u8 = 0;

/// libhelpers' call context (`__HContext`), as SDL fills it: the callback, then
/// words libhelpers passes along, the fourth set for a subscription.
const CONTEXT_WORDS: usize = 6;
const SUBSCRIBES: usize = 3;

/// The app's own context in SDL's place: libhelpers' words, with [`answered`]
/// as the callback, then SDL's context.
#[repr(C)]
struct Reply {
    words: [usize; CONTEXT_WORDS],
    sdl: *mut usize,
    answered: AtomicBool,
}

// SAFETY: SDL's context is only handed back to SDL's callback, once.
unsafe impl Sync for Reply {}
// SAFETY: as above.
unsafe impl Send for Reply {}

/// Puts the app between LG's SDL and the TV's services, before `SDL_Init`.
///
/// # Safety
///
/// Call it once, before `SDL_Init`, on the thread that calls it.
pub(crate) unsafe fn tap(sdl: &Lib) {
    // SAFETY: the types are LG's: `int LoadWEBOSBASELibrary(void)`, and the two
    // exported variables, each a function pointer.
    let (load, call_slot, message_slot) = unsafe {
        (
            sdl.sym::<unsafe extern "C" fn() -> c_int>("LoadWEBOSBASELibrary"),
            sdl.sym::<*mut AtomicUsize>("HELPER_HLunaServiceCall"),
            sdl.sym::<*mut AtomicUsize>("HELPER_HLunaServiceMessage"),
        )
    };
    let (Some(load), Some(call_slot), Some(message_slot)) = (load, call_slot, message_slot) else {
        return;
    };
    // SAFETY: SDL's own loader, which SDL_Init calls again and finds done.
    if unsafe { load() } != 0 {
        crate::log::line("luna: LG's SDL couldn't load its helpers; its calls are left as they are");
        return;
    }
    let Some(helpers) = Lib::open_loaded(&["libhelpers.so.2"]) else { return };
    // SAFETY: libhelpers' exported functions, looked up for their addresses.
    let (real_call, real_message) =
        unsafe { (helpers.sym::<usize>("HLunaServiceCall"), helpers.sym::<usize>("HLunaServiceMessage")) };
    // SAFETY: the exported variables are pointer-sized and aligned, and only SDL's
    // thread, this one, reads them before SDL_Init.
    let (call_slot, message_slot) = unsafe { (&*call_slot, &*message_slot) };
    let (held_call, held_message) = (call_slot.load(Ordering::Acquire), message_slot.load(Ordering::Acquire));
    if real_call != Some(held_call) || real_message != Some(held_message) || held_call == 0 || held_message == 0 {
        crate::log::line("luna: LG's SDL holds other calls than libhelpers'; they are left as they are");
        return;
    }
    CALL.store(held_call, Ordering::Release);
    MESSAGE.store(held_message, Ordering::Release);
    call_slot.store(call as Call as usize, Ordering::Release);
    message_slot.store(message as Message as usize, Ordering::Release);
}

/// The window is open: calls and answers no longer go to the log.
pub(crate) fn started() {
    STARTING.store(false, Ordering::Release);
}

/// What the app does with a call SDL makes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Handling {
    /// Made as SDL made it.
    Pass,
    /// Made with the app's reply in SDL's place, which tells SDL after
    /// [`WAIT`] that the call was turned down.
    Bounded,
    /// Not made: SDL waits for its answer without a limit and gets nothing the
    /// app needs from it.
    LeftOut,
}

pub(crate) fn handling(uri: &str, payload: &str) -> Handling {
    match uri {
        "luna://com.webos.service.config/getConfigs" if payload.contains("tv.model.moduleInchType") => {
            Handling::LeftOut
        }
        "luna://com.webos.applicationManager/getAppInfo"
        | "luna://com.webos.service.panelcontroller/getPanelResolution" => Handling::Bounded,
        _ => Handling::Pass,
    }
}

/// `HLunaServiceCall` in SDL's place.
unsafe extern "C" fn call(uri: *const c_char, payload: *const c_char, context: *mut c_void) -> c_int {
    // SAFETY: SDL passes NUL-terminated strings, or null.
    let (u, p) = unsafe { (text(uri), text(payload)) };
    if STARTING.load(Ordering::Acquire) {
        crate::log::line(&format!("luna: SDL calls {u} {}", clip(&p)));
    }
    match handling(&u, &p) {
        Handling::LeftOut => {
            crate::log::line(&format!("luna: SDL's call to {u} is left out: SDL would wait for it without a limit"));
            -1
        }
        // SAFETY: SDL's context, filled for libhelpers.
        Handling::Bounded if !context.is_null() && unsafe { *(context as *const usize).add(SUBSCRIBES) } == 0 => {
            // SAFETY: as above.
            unsafe { bounded(&u, uri, payload, context as *mut usize) }
        }
        // SAFETY: libhelpers' function, checked in `tap`, with SDL's arguments.
        _ => unsafe { real_call(uri, payload, context) },
    }
}

/// Makes SDL's call with a [`Reply`] in place of SDL's context, and tells SDL
/// the call was turned down if the TV hasn't answered in [`WAIT`].
///
/// # Safety
///
/// `uri` and `payload` are SDL's, and `sdl` is SDL's context for one reply.
unsafe fn bounded(name: &str, uri: *const c_char, payload: *const c_char, sdl: *mut usize) -> c_int {
    let mut words = [0; CONTEXT_WORDS];
    // SAFETY: SDL allocates its context with at least these words.
    unsafe { std::ptr::copy_nonoverlapping(sdl, words.as_mut_ptr(), CONTEXT_WORDS) };
    words[0] = answered as Callback as usize;
    // Kept for the process's life: an answer can still come after SDL was told
    // there was none, and two calls are made at most.
    let reply: &'static Reply = Box::leak(Box::new(Reply { words, sdl, answered: AtomicBool::new(false) }));
    // SAFETY: libhelpers' function, checked in `tap`, with SDL's strings and a
    // context laid out as SDL's.
    let made = unsafe { real_call(uri, payload, reply as *const Reply as *mut c_void) };
    if made != 0 {
        return made;
    }
    let called = name.to_owned();
    let watch = std::thread::Builder::new().name("pley-luna-wait".into()).spawn(move || {
        std::thread::sleep(WAIT);
        if !reply.answered.swap(true, Ordering::AcqRel) {
            crate::log::line(&format!(
                "luna: no answer from {called} in {} s; SDL is told it was turned down",
                WAIT.as_secs()
            ));
            let message = &NO_ANSWER_MESSAGE as *const u8 as *mut c_void;
            // SAFETY: SDL's callback, with SDL's context, once, and a message
            // only `message` reads.
            unsafe { deliver(reply.sdl, std::ptr::null_mut(), message) };
        }
    });
    if let Err(e) = watch {
        crate::log::line(&format!("luna: SDL waits for {name} without a limit: {e}"));
    }
    0
}

/// The TV's reply to a bounded call: on to SDL, unless SDL was already told
/// there was none.
unsafe extern "C" fn answered(handle: *mut c_void, message: *mut c_void, context: *mut c_void) -> c_int {
    // SAFETY: the context is the app's [`Reply`], kept for the process's life.
    let reply = unsafe { &*(context as *const Reply) };
    if reply.answered.swap(true, Ordering::AcqRel) {
        crate::log::line("luna: an answer came after SDL was told there was none; it is dropped");
        return 1;
    }
    // SAFETY: SDL's callback with SDL's context, once.
    unsafe { deliver(reply.sdl, handle, message) }
}

/// SDL's callback, as libhelpers would call it.
///
/// # Safety
///
/// `sdl` is SDL's context, not yet answered.
unsafe fn deliver(sdl: *mut usize, handle: *mut c_void, message: *mut c_void) -> c_int {
    // SAFETY: the first word of SDL's context is its callback.
    let callback = unsafe { std::mem::transmute::<usize, Callback>(*sdl) };
    // SAFETY: called as libhelpers calls it.
    unsafe { callback(handle, message, sdl as *mut c_void) }
}

/// `HLunaServiceMessage` in SDL's place.
unsafe extern "C" fn message(msg: *mut c_void) -> *const c_char {
    let answer = if std::ptr::eq(msg as *const u8, &NO_ANSWER_MESSAGE) {
        NO_ANSWER.as_ptr()
    } else {
        // SAFETY: libhelpers' function, checked in `tap`, with SDL's argument.
        unsafe { std::mem::transmute::<usize, Message>(MESSAGE.load(Ordering::Acquire))(msg) }
    };
    if STARTING.load(Ordering::Acquire) {
        // SAFETY: a NUL-terminated text, or null.
        crate::log::line(&format!("luna: SDL reads {}", clip(&unsafe { text(answer) })));
    }
    answer
}

/// libhelpers' `HLunaServiceCall`.
///
/// # Safety
///
/// As libhelpers' function, after [`tap`] found it.
unsafe fn real_call(uri: *const c_char, payload: *const c_char, context: *mut c_void) -> c_int {
    // SAFETY: libhelpers' function, checked in `tap`.
    unsafe { std::mem::transmute::<usize, Call>(CALL.load(Ordering::Acquire))(uri, payload, context) }
}

unsafe fn text(raw: *const c_char) -> String {
    if raw.is_null() {
        return "(none)".into();
    }
    // SAFETY: the caller promises a NUL-terminated string.
    unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned()
}

pub(crate) fn clip(text: &str) -> String {
    match text.char_indices().nth(LOGGED) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panels_size_is_left_out_and_the_waits_that_end_on_any_answer_are_bounded() {
        let config = "luna://com.webos.service.config/getConfigs";
        assert_eq!(handling(config, r#"{"configNames":["tv.model.moduleInchType"]}"#), Handling::LeftOut);
        assert_eq!(handling(config, r#"{"configNames":["tv.hw.emmcSize","tv.hw.dramSize"]}"#), Handling::Pass);
        let app_info = "luna://com.webos.applicationManager/getAppInfo";
        assert_eq!(handling(app_info, r#"{"id":"app.pley.tv"}"#), Handling::Bounded);
        assert_eq!(handling("luna://com.webos.service.panelcontroller/getPanelResolution", "{}"), Handling::Bounded);
        assert_eq!(handling("luna://com.webos.applicationManager/registerNativeApp", "{}"), Handling::Pass);
        assert_eq!(handling("luna://com.webos.service.tvpower/power/getPowerState", "{}"), Handling::Pass);
    }

    #[test]
    fn sdl_hears_once_whether_the_tv_answered_or_not() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn sdl_callback(_: *mut c_void, message: *mut c_void, _: *mut c_void) -> c_int {
            assert!(!message.is_null());
            CALLS.fetch_add(1, Ordering::SeqCst);
            1
        }
        let mut sdl = [sdl_callback as Callback as usize, 0, 0, 0, 0, 1];
        let words = [answered as Callback as usize, 0, 0, 0, 0, 1];
        let reply = Reply { words, sdl: sdl.as_mut_ptr(), answered: AtomicBool::new(false) };
        let context = &reply as *const Reply as *mut c_void;
        let message = &NO_ANSWER_MESSAGE as *const u8 as *mut c_void;
        // SAFETY: the reply's context and a message the callback only checks.
        unsafe {
            assert_eq!(answered(std::ptr::null_mut(), message, context), 1);
            assert_eq!(answered(std::ptr::null_mut(), message, context), 1);
        }
        assert_eq!(CALLS.load(Ordering::SeqCst), 1, "a second answer is dropped");
    }

    #[test]
    fn sdl_reads_no_answer_as_a_call_turned_down() {
        let msg = &NO_ANSWER_MESSAGE as *const u8 as *mut c_void;
        // SAFETY: the no-answer message, which never reaches libhelpers.
        let text = unsafe { text(message(msg)) };
        assert!(text.contains(r#""returnValue":false"#), "{text}");
    }

    #[test]
    fn a_long_answer_is_clipped() {
        assert_eq!(clip("short"), "short");
        let long = "é".repeat(LOGGED + 5);
        assert_eq!(clip(&long).chars().count(), LOGGED + 1);
        assert!(clip(&long).ends_with('…'));
    }
}
