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
//!   `SDL_Init`, for the lifecycle version in its `appinfo.json`, which says
//!   how SDL registers the app (`registerApp` for 2, `registerNativeApp`
//!   before). On a newly set up 2026 set no answer came for the TV's first
//!   minutes, and the app stayed on its launch picture; after that, webOS 11
//!   turns the call down for an app from Developer Mode, SDL registers the
//!   app the older way, and the application manager refuses it, its
//!   `appinfo.json` being on version 2. So SDL gets its answer from the app:
//!   the app's own `appinfo.json`, as the application manager gives it.
//! - The panel's resolution, after the window is made. Any answer ends the
//!   wait: the call goes to the TV with the app's own reply in SDL's place, and
//!   if the TV hasn't answered in [`WAIT`], SDL is told the call was turned
//!   down, as webOS 11 answers it, and an answer that comes later is dropped.
//! - The panel's size in inches (`com.webos.service.config/getConfigs`,
//!   `tv.model.moduleInchType`), inside `SDL_Init`. Only a successful answer
//!   ends the wait, and SDL only works out the screen's DPI from it, which the
//!   app never reads: the call is left out, fails at once, and SDL goes on as
//!   it does when the services can't be reached.
//!
//! Until the window is open, SDL's calls are made in order on a thread of the
//! app's (`pley-luna-call`), and SDL hears at once that they were made: until
//! the TV first answers the app, libhelpers spins for up to 10 seconds in each
//! call, and SDL waits for none of the others' answers.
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

/// The most of `appinfo.json` that is read: it is under a kilobyte.
const MAX_APP_INFO: u64 = 64 * 1024;

/// The message SDL is handed with the app's own `getAppInfo` answer.
static APP_INFO_MESSAGE: u8 = 0;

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
    /// Answered by the app, from its `appinfo.json`.
    Answered,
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
        "luna://com.webos.applicationManager/getAppInfo" => Handling::Answered,
        "luna://com.webos.service.panelcontroller/getPanelResolution" => Handling::Bounded,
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
        Handling::Answered if one_reply(context) && app_info().is_some() => {
            crate::log::line(&format!("luna: SDL's call to {u} is answered from the app's appinfo.json"));
            let message = &APP_INFO_MESSAGE as *const u8 as *mut c_void;
            // SAFETY: SDL's callback with its context, once, before SDL waits
            // (it neither frees nor reads the context after the call), and a
            // message only `message` reads.
            unsafe { deliver(context as *mut usize, std::ptr::null_mut(), message) };
            0
        }
        Handling::Answered | Handling::Bounded if one_reply(context) => {
            // SAFETY: as above.
            unsafe { bounded(&u, uri, payload, context as *mut usize) }
        }
        _ if STARTING.load(Ordering::Acquire) => {
            // Copies: SDL builds the payload on its stack.
            // SAFETY: SDL passes NUL-terminated strings, or null.
            let job =
                unsafe { Job { uri: owned(uri), payload: owned(payload), context: context as usize, reply: None } };
            match submit(job) {
                Ok(()) => 0,
                // SAFETY: libhelpers' function, checked in `tap`, with SDL's arguments.
                Err(_) => unsafe { real_call(uri, payload, context) },
            }
        }
        // SAFETY: as above.
        _ => unsafe { real_call(uri, payload, context) },
    }
}

/// A call made on the app's thread.
struct Job {
    uri: Option<std::ffi::CString>,
    payload: Option<std::ffi::CString>,
    context: usize,
    /// The app's reply in SDL's place, told when the call can't be made.
    reply: Option<&'static Reply>,
}

/// Hands a call to the app's thread, started on the first; gives the call
/// back when there is no thread.
fn submit(job: Job) -> Result<(), Job> {
    static CALLS: std::sync::OnceLock<Option<std::sync::Mutex<std::sync::mpsc::Sender<Job>>>> =
        std::sync::OnceLock::new();
    let calls = CALLS.get_or_init(|| {
        let (send, receive) = std::sync::mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new().name("pley-luna-call".into()).spawn(move || {
            for job in receive {
                // SAFETY: libhelpers' function, checked in `tap`, with copies of
                // SDL's strings and SDL's context, or one laid out as it.
                let made = unsafe { real_call(ptr(&job.uri), ptr(&job.payload), job.context as *mut c_void) };
                if made != 0 {
                    let uri = job.uri.as_deref().map(CStr::to_string_lossy).unwrap_or_default();
                    match job.reply {
                        Some(reply) => {
                            no_answer(reply, &format!("luna: {uri} couldn't be called; SDL is told it was turned down"))
                        }
                        None => crate::log::line(&format!("luna: SDL's call to {uri} couldn't be made")),
                    }
                }
            }
        });
        match spawned {
            Ok(_) => Some(std::sync::Mutex::new(send)),
            Err(e) => {
                crate::log::line(&format!("luna: SDL's calls are made on SDL's thread: {e}"));
                None
            }
        }
    });
    match calls {
        Some(send) => send.lock().unwrap_or_else(|e| e.into_inner()).send(job).map_err(|e| e.0),
        None => Err(job),
    }
}

/// Whether SDL's context asks for one reply, as SDL's waited calls do.
fn one_reply(context: *mut c_void) -> bool {
    // SAFETY: SDL's context, filled for libhelpers, at least CONTEXT_WORDS long.
    !context.is_null() && unsafe { *(context as *const usize).add(SUBSCRIBES) } == 0
}

/// The application manager's answer about the app, made from its
/// `appinfo.json` beside the program, once; `None` when it can't be read.
fn app_info() -> Option<&'static CStr> {
    static ANSWER: std::sync::OnceLock<Option<std::ffi::CString>> = std::sync::OnceLock::new();
    ANSWER
        .get_or_init(|| {
            use std::io::Read;
            let path = std::env::current_exe().ok()?.with_file_name("appinfo.json");
            let mut text = String::new();
            std::fs::File::open(&path).ok()?.take(MAX_APP_INFO).read_to_string(&mut text).ok()?;
            let answer = app_info_answer(&text);
            if answer.is_none() {
                crate::log::line(&format!("luna: {} isn't an app's appinfo.json", path.display()));
            }
            std::ffi::CString::new(answer?).ok()
        })
        .as_deref()
}

/// `getAppInfo`'s answer for an app whose `appinfo.json` is `text`.
pub(crate) fn app_info_answer(text: &str) -> Option<String> {
    let info: serde_json::Value = serde_json::from_str(text).ok()?;
    info.as_object()?;
    Some(serde_json::json!({ "returnValue": true, "appInfo": info }).to_string())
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
    // there was none, and a call or two are made so at most.
    let reply: &'static Reply = Box::leak(Box::new(Reply { words, sdl, answered: AtomicBool::new(false) }));
    let context = reply as *const Reply as usize;
    // Copies: SDL builds the payload on its stack, which is gone once SDL heard.
    // SAFETY: SDL passes NUL-terminated strings, or null.
    let job = unsafe { Job { uri: owned(uri), payload: owned(payload), context, reply: Some(reply) } };
    if submit(job).is_err() {
        crate::log::line(&format!("luna: SDL waits for {name} without a limit"));
        // SAFETY: libhelpers' function, checked in `tap`, with SDL's strings and a
        // context laid out as SDL's.
        return unsafe { real_call(uri, payload, context as *mut c_void) };
    }
    let called = name.to_owned();
    let watch = std::thread::Builder::new().name("pley-luna-wait".into()).spawn(move || {
        std::thread::sleep(WAIT);
        let why = format!("luna: no answer from {called} in {} s; SDL is told it was turned down", WAIT.as_secs());
        no_answer(reply, &why);
    });
    if let Err(e) = watch {
        crate::log::line(&format!("luna: SDL waits for {name} without a limit: {e}"));
    }
    0
}

/// Tells SDL its call was turned down, unless it heard already.
fn no_answer(reply: &Reply, why: &str) {
    if !reply.answered.swap(true, Ordering::AcqRel) {
        crate::log::line(why);
        let message = &NO_ANSWER_MESSAGE as *const u8 as *mut c_void;
        // SAFETY: SDL's callback, with SDL's context, once, and a message only
        // `message` reads.
        unsafe { deliver(reply.sdl, std::ptr::null_mut(), message) };
    }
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
    } else if std::ptr::eq(msg as *const u8, &APP_INFO_MESSAGE) {
        app_info().map_or(NO_ANSWER.as_ptr(), CStr::as_ptr)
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

/// A copy of a C string, or `None` for null.
///
/// # Safety
///
/// `raw` is NUL-terminated, or null.
unsafe fn owned(raw: *const c_char) -> Option<std::ffi::CString> {
    // SAFETY: as the caller promises.
    (!raw.is_null()).then(|| unsafe { CStr::from_ptr(raw) }.to_owned())
}

fn ptr(s: &Option<std::ffi::CString>) -> *const c_char {
    s.as_deref().map_or(std::ptr::null(), CStr::as_ptr)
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
        assert_eq!(handling(app_info, r#"{"id":"app.pley.tv"}"#), Handling::Answered);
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
    fn sdl_learns_the_lifecycle_version_from_the_apps_own_appinfo() {
        let shipped = include_str!("../../../../appinfo.json");
        let answer: serde_json::Value = serde_json::from_str(&app_info_answer(shipped).unwrap()).unwrap();
        assert_eq!(answer["returnValue"], true);
        assert_eq!(answer["appInfo"]["id"], "app.pley.tv");
        assert_eq!(answer["appInfo"]["nativeLifeCycleInterfaceVersion"], 2);
        assert_eq!(app_info_answer("[1, 2]"), None);
        assert_eq!(app_info_answer("{"), None);
    }

    #[test]
    fn a_long_answer_is_clipped() {
        assert_eq!(clip("short"), "short");
        let long = "é".repeat(LOGGED + 5);
        assert_eq!(clip(&long).chars().count(), LOGGED + 1);
        assert!(clip(&long).ends_with('…'));
    }
}
