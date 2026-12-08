//! What LG's SDL asks the TV's services as it starts, and the one question
//! left out.
//!
//! LG's SDL (2.0.14, webOS 7 and later) calls the TV's services through
//! function pointers it exports, `HELPER_HLunaServiceCall` and
//! `HELPER_HLunaServiceMessage`, which `LoadWEBOSBASELibrary` fills from
//! `libhelpers.so.2` once, and which `SDL_Init` leaves alone when they're
//! already filled. So the app fills them first and puts its own functions in
//! between: until the window is open, each call SDL makes and each answer it
//! reads goes to the log, and the call that can stop SDL for good is left out.
//!
//! That call is the panel's size in inches
//! (`com.webos.service.config/getConfigs`, `tv.model.moduleInchType`): inside
//! `SDL_Init` SDL waits for its answer without a limit, and an answer that
//! isn't a success never ends the wait. SDL only works out the screen's DPI
//! from it, which the app never reads. Left out, the call fails at once, and
//! SDL goes on as it does when the TV's services can't be reached.
//!
//! An SDL without the pointers (webOS 4 to 6), or with pointers that hold
//! something other than libhelpers' own functions, is left alone.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::dl::Lib;

type Call = unsafe extern "C" fn(*const c_char, *const c_char, *mut c_void) -> c_int;
type Message = unsafe extern "C" fn(*mut c_void) -> *const c_char;

static CALL: AtomicUsize = AtomicUsize::new(0);
static MESSAGE: AtomicUsize = AtomicUsize::new(0);
/// Until the window is open, calls and answers go to the log.
static STARTING: AtomicBool = AtomicBool::new(true);

/// The longest call or answer the log keeps.
const LOGGED: usize = 400;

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

/// Whether SDL's call is the one left out.
pub(crate) fn left_out(uri: &str, payload: &str) -> bool {
    uri == "luna://com.webos.service.config/getConfigs" && payload.contains("tv.model.moduleInchType")
}

/// `HLunaServiceCall(uri, payload, reply)`: 0 when the call is made, and SDL
/// then waits for the reply; anything else, and SDL frees `reply` and goes on.
unsafe extern "C" fn call(uri: *const c_char, payload: *const c_char, reply: *mut c_void) -> c_int {
    // SAFETY: SDL passes NUL-terminated strings, or null.
    let (u, p) = unsafe { (text(uri), text(payload)) };
    if left_out(&u, &p) {
        crate::log::line(&format!("luna: SDL's {u} {p} is left out: SDL would wait for it without a limit"));
        return -1;
    }
    if STARTING.load(Ordering::Acquire) {
        crate::log::line(&format!("luna: SDL calls {u} {}", clip(&p)));
    }
    // SAFETY: libhelpers' function, checked in `tap`, with SDL's arguments.
    unsafe { std::mem::transmute::<usize, Call>(CALL.load(Ordering::Acquire))(uri, payload, reply) }
}

/// `HLunaServiceMessage(message)`: the answer's text, which SDL's callbacks read.
unsafe extern "C" fn message(msg: *mut c_void) -> *const c_char {
    // SAFETY: libhelpers' function, checked in `tap`, with SDL's argument.
    let answer = unsafe { std::mem::transmute::<usize, Message>(MESSAGE.load(Ordering::Acquire))(msg) };
    if STARTING.load(Ordering::Acquire) {
        // SAFETY: libhelpers returns the message's NUL-terminated text, or null.
        crate::log::line(&format!("luna: SDL reads {}", clip(&unsafe { text(answer) })));
    }
    answer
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
    fn only_the_panels_size_is_left_out() {
        let config = "luna://com.webos.service.config/getConfigs";
        assert!(left_out(config, r#"{"configNames":["tv.model.moduleInchType"]}"#));
        assert!(!left_out(config, r#"{"configNames":["tv.hw.emmcSize","tv.hw.dramSize"]}"#));
        assert!(!left_out("luna://com.webos.applicationManager/getAppInfo", r#"{"id":"app.pley.tv"}"#));
        assert!(!left_out("luna://com.webos.service.panelcontroller/getPanelResolution", "{}"));
    }

    #[test]
    fn a_long_answer_is_clipped() {
        assert_eq!(clip("short"), "short");
        let long = "é".repeat(LOGGED + 5);
        assert_eq!(clip(&long).chars().count(), LOGGED + 1);
        assert!(clip(&long).ends_with('…'));
    }
}
