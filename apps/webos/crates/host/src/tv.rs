//! The app on the TV: `pley-webos`'s window over the firmware's SDL2, its device (facts, data
//! folder, capability report, media pipeline) and its log file.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use pley_core::{Device, Http, Store};
use pley_platform::Platform;
use pley_webos::{WebosDevice, WebosPlatform, startup};

use crate::App;
use crate::args::Args;
use crate::{logger, run};

/// Runs the app on the TV until the TV closes it.
pub fn main(app: &App, args: &Args, started: f64) -> Result<(), String> {
    // SAFETY: the first thing the app does, before any other thread exists: it sets environment
    // variables LG's SDL reads.
    unsafe { pley_webos::sdl::prepare() };
    // The log starts before the window, so a start that hangs in LG's SDL says where; the app
    // started again by the startup guard adds to it.
    let restarted = startup::restarted();
    let dir = Path::new(pley_webos::log::LOG_DIR);
    let opened = if restarted { pley_webos::log::resume(dir) } else { pley_webos::log::start(dir) };
    if let Err(e) = opened {
        eprintln!("no log file: {e}");
    }
    // Lines go to stderr, which the TV's log captures.
    logger::init(None, args.verbose);
    log::info!("Pley for LG TV {}", app.version);
    if restarted {
        log::warn!("startup: started again, without the application manager");
    }
    let guard = startup::Guard::start(startup::LIMIT);
    // SAFETY: the environment is set, and this thread keeps the window.
    let platform = unsafe { WebosPlatform::new() }.map_err(|e| format!("no window: {}", e.0))?;
    guard.opened();
    let luna = pley_webos::Luna::start();
    let device: Arc<dyn Device> = Arc::new(WebosDevice::new(luna, platform.waker(), app.version));
    let info = device.info();
    let dir = device.data_dir().join("store");
    let store = if info.data_durable { Store::open(&dir) } else { Store::open_volatile(&dir) }
        .map_err(|e| format!("the data folder can't be used: {e}"))?;
    let http = Http::network(&info.user_agent);
    // Up to webOS 5 the TV leaves the app itself (Back on the first page shows Home); the loop ends
    // on SDL's quit, or on Exit in "Exit Pley?" from webOS 6.
    run::run(app, platform, device, store, http, args, started, Arc::new(AtomicBool::new(false)), &|_| {})
}
