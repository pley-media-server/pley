//! The console as the app sees it: its model and system, folders, network address, language and
//! clock, what plays on it, and leaving it.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};

use pley_base::{Tier, Waker};
use pley_core::media::NullEngine;
use pley_core::{CapsOverrides, CapsReport, Device, DeviceEvent, DeviceInfo, PlayerEngine};
use pley_platform::Platform;
use windows::ApplicationModel::Core::CoreApplication;
use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Networking::HostNameType;
use windows::Storage::ApplicationData;
use windows::System::Display::DisplayRequest;
use windows::System::Profile::AnalyticsInfo;
use windows::System::UserProfile::GlobalizationPreferences;
use windows::Win32::Gaming::{
    GAMING_DEVICE_DEVICE_ID_XBOX_ONE, GAMING_DEVICE_DEVICE_ID_XBOX_ONE_S, GAMING_DEVICE_DEVICE_ID_XBOX_ONE_X,
    GAMING_DEVICE_DEVICE_ID_XBOX_ONE_X_DEVKIT, GAMING_DEVICE_DEVICE_ID_XBOX_SERIES_S,
    GAMING_DEVICE_DEVICE_ID_XBOX_SERIES_X, GAMING_DEVICE_DEVICE_ID_XBOX_SERIES_X_DEVKIT,
    GetGamingDeviceModelInformation,
};
use windows::core::Result;

use crate::narrator::Narrator;
use crate::window::{BackLeaves, XboxWindow};

/// The consoles, by what they can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Console {
    /// The Xbox One of 2013, which shows neither 4K nor HDR.
    One,
    OneS,
    OneX,
    SeriesS,
    SeriesX,
    /// A computer, or a console newer than the app.
    Other,
}

impl Console {
    fn this() -> Console {
        // SAFETY: fills a structure of its own.
        match unsafe { GetGamingDeviceModelInformation() }.map(|i| i.deviceId) {
            Ok(GAMING_DEVICE_DEVICE_ID_XBOX_ONE) => Console::One,
            Ok(GAMING_DEVICE_DEVICE_ID_XBOX_ONE_S) => Console::OneS,
            Ok(GAMING_DEVICE_DEVICE_ID_XBOX_ONE_X | GAMING_DEVICE_DEVICE_ID_XBOX_ONE_X_DEVKIT) => Console::OneX,
            Ok(GAMING_DEVICE_DEVICE_ID_XBOX_SERIES_S) => Console::SeriesS,
            Ok(GAMING_DEVICE_DEVICE_ID_XBOX_SERIES_X | GAMING_DEVICE_DEVICE_ID_XBOX_SERIES_X_DEVKIT) => {
                Console::SeriesX
            }
            _ => Console::Other,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Console::One => "Xbox One",
            Console::OneS => "Xbox One S",
            Console::OneX => "Xbox One X",
            Console::SeriesS => "Xbox Series S",
            Console::SeriesX => "Xbox Series X",
            Console::Other => "Xbox",
        }
    }

    fn tier(self) -> Tier {
        match self {
            Console::One | Console::OneS => Tier::Mid,
            _ => Tier::High,
        }
    }
}

/// Keeps the screen on; only this module uses the object, one call at a time.
struct Awake(DisplayRequest);

// SAFETY: `DisplayRequest` is agile (its class is marked so); the mutex around it orders its calls.
unsafe impl Send for Awake {}

struct Inner {
    info: DeviceInfo,
    console: Console,
    data: PathBuf,
    cache: PathBuf,
    back_leaves: BackLeaves,
    narrator: Option<Narrator>,
    awake: Mutex<(Option<Awake>, bool)>,
    subscribers: Mutex<Vec<Sender<DeviceEvent>>>,
    network: Mutex<Option<Ipv4Addr>>,
    waker: Waker,
}

/// The console.
#[derive(Clone)]
pub struct XboxDevice {
    inner: Arc<Inner>,
}

impl XboxDevice {
    /// The console `window` is on.
    pub fn new(app_version: &str, window: &XboxWindow) -> Result<XboxDevice> {
        let folders = ApplicationData::Current()?;
        let console = Console::this();
        let build = system_build().unwrap_or_default();
        let model = match (console, AnalyticsInfo::DeviceForm()) {
            // A console the app doesn't know yet says its own name.
            (Console::Other, Ok(form)) if form.to_string().starts_with("Xbox") => form.to_string(),
            _ => console.name().to_string(),
        };
        let info = DeviceInfo {
            maker: "Microsoft".into(),
            os: format!("Xbox OS {build}"),
            os_major: 0,
            firmware: None,
            app_version: app_version.into(),
            user_agent: format!("pleyXbox/{app_version} (Xbox OS {build}; {model})"),
            data_durable: true,
            model,
        };
        let device = XboxDevice {
            inner: Arc::new(Inner {
                info,
                console,
                data: PathBuf::from(folders.LocalFolder()?.Path()?.to_os_string()),
                cache: PathBuf::from(folders.LocalCacheFolder()?.Path()?.to_os_string()),
                back_leaves: window.back_leaves(),
                narrator: window.narrator(),
                awake: Mutex::new((DisplayRequest::new().ok().map(Awake), false)),
                subscribers: Mutex::new(Vec::new()),
                network: Mutex::new(address()),
                waker: window.waker(),
            }),
        };
        device.watch_network()?;
        Ok(device)
    }

    fn watch_network(&self) -> Result<()> {
        let weak = Arc::downgrade(&self.inner);
        NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
            let Some(inner) = weak.upgrade() else { return Ok(()) };
            // Another network, maybe: the server proves itself again before its next token.
            pley_core::auth::network_may_have_changed();
            let ipv4 = address();
            *inner.network.lock().unwrap_or_else(PoisonError::into_inner) = ipv4;
            inner.send(DeviceEvent::Network { connected: ipv4.is_some(), ipv4 });
            Ok(())
        }))?;
        Ok(())
    }
}

impl Inner {
    fn send(&self, event: DeviceEvent) {
        self.subscribers.lock().unwrap_or_else(PoisonError::into_inner).retain(|tx| tx.send(event.clone()).is_ok());
        self.waker.wake();
    }
}

impl Device for XboxDevice {
    fn info(&self) -> DeviceInfo {
        self.inner.info.clone()
    }

    fn data_dir(&self) -> PathBuf {
        self.inner.data.clone()
    }

    fn cache_dir(&self) -> PathBuf {
        self.inner.cache.clone()
    }

    /// Windows keeps its fonts where every app may read them.
    fn font_dirs(&self) -> Vec<PathBuf> {
        vec![PathBuf::from("C:\\Windows\\Fonts")]
    }

    fn tier(&self) -> Tier {
        self.inner.console.tier()
    }

    fn caps(&self, _overrides: &CapsOverrides) -> CapsReport {
        CapsReport::default()
    }

    fn local_ipv4(&self) -> Option<Ipv4Addr> {
        *self.inner.network.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn clock_24h(&self) -> bool {
        GlobalizationPreferences::Clocks().and_then(|c| c.GetAt(0)).is_ok_and(|c| c.to_string().starts_with("24"))
    }

    fn languages(&self) -> Vec<String> {
        GlobalizationPreferences::Languages()
            .map(|l| l.into_iter().map(|tag| tag.to_string()).collect())
            .unwrap_or_default()
    }

    fn screen_reader(&self) -> bool {
        self.inner.narrator.as_ref().is_some_and(Narrator::listening)
    }

    fn speak(&self, text: &str) {
        if let Some(narrator) = &self.inner.narrator {
            narrator.say(text);
        }
    }

    fn keep_awake(&self, on: bool) {
        let mut awake = self.inner.awake.lock().unwrap_or_else(PoisonError::into_inner);
        let (Some(request), was) = &*awake else { return };
        if *was == on {
            return;
        }
        let asked = if on { request.0.RequestActive() } else { request.0.RequestRelease() };
        match asked {
            Ok(()) => awake.1 = on,
            Err(e) => log::warn!("the screen may dim: {e}"),
        }
    }

    fn exit(&self) {
        if let Err(e) = CoreApplication::Exit() {
            log::warn!("the app doesn't close: {e}");
        }
    }

    fn back_leaves(&self, leaves: bool) {
        self.inner.back_leaves.set(leaves);
    }

    fn engine(&self) -> Box<dyn PlayerEngine> {
        Box::new(NullEngine::default())
    }

    fn subscribe(&self, tx: Sender<DeviceEvent>) {
        self.inner.subscribers.lock().unwrap_or_else(PoisonError::into_inner).push(tx);
    }
}

/// The system's version as Settings on the console shows it: `10.0.26100.4061`.
fn system_build() -> Option<String> {
    let v: u64 = AnalyticsInfo::VersionInfo().ok()?.DeviceFamilyVersion().ok()?.to_string().parse().ok()?;
    let part = |shift: u32| (v >> shift) & 0xFFFF;
    Some(format!("{}.{}.{}.{}", part(48), part(32), part(16), part(0)))
}

/// The console's address on the network its way to the internet goes through, else on any.
fn address() -> Option<Ipv4Addr> {
    let main = NetworkInformation::GetInternetConnectionProfile()
        .and_then(|p| p.NetworkAdapter())
        .and_then(|a| a.NetworkAdapterId())
        .ok();
    let mut any = None;
    for host in NetworkInformation::GetHostNames().ok()? {
        if host.Type() != Ok(HostNameType::Ipv4) {
            continue;
        }
        let Some(ip) = host.CanonicalName().ok().and_then(|n| n.to_string().parse::<Ipv4Addr>().ok()) else { continue };
        let on = host.IPInformation().and_then(|i| i.NetworkAdapter()).and_then(|a| a.NetworkAdapterId()).ok();
        if main.is_some() && on == main {
            return Some(ip);
        }
        any = any.or(Some(ip)).filter(|ip| !ip.is_link_local());
    }
    any
}
