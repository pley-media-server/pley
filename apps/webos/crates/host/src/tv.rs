//! The app on the TV: `pley-webos`'s window over the firmware's SDL2, its device (facts, data
//! folder, capability report, media pipeline) and its log file.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use pley_core::{Device, Http, Store};
use pley_platform::Platform;
use pley_webos::{WebosDevice, WebosPlatform};

use crate::App;
use crate::args::Args;
use crate::{logger, run};

/// Runs the app on the TV until the TV closes it. `ignored` is what the command line held that
/// isn't an option, said in the log: the TV starts the app, so nothing it passes stops it.
pub fn main(app: &App, args: &Args, ignored: Option<&str>, started: f64) -> Result<(), String> {
    // SAFETY: the first thing the app does, before any other thread exists: LG's SDL reads these
    // environment variables.
    unsafe { pley_webos::sdl::set_hints() };
    // The log comes before the window, so that it says why the app couldn't start.
    if let Err(e) = pley_webos::log::start(Path::new(pley_webos::log::LOG_DIR)) {
        eprintln!("no log file: {e}");
    }
    // Lines go to stderr, which the TV's log captures.
    logger::init(None, args.verbose);
    log::info!("Pley for LG TV {}", app.version);
    if let Some(why) = ignored {
        log::warn!("the command line is ignored: {why}");
    }
    let platform = WebosPlatform::new().map_err(|e| format!("no window: {}", e.0))?;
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

/// Hands the log's last lines to its file before the app leaves: the process's exit doesn't wait
/// for them, and after a failure they say why.
pub fn finish() {
    pley_webos::log::finish();
}
