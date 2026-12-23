//! The app's window (a `CoreWindow`): its events, its size, and frames shown at the screen's pace.
//!
//! B is also the system's: what the app leaves unhandled takes the person back to where they came
//! from, which is how an Xbox app is left. [`BackLeaves`] says when.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pley_base::{Key, KeyEvent, Point, PointerEvent, RgbaImage, Waker};
use pley_d3d::Screen;
use pley_platform::{Platform, PlatformEvent, VideoWindow};
use windows::ApplicationModel::Core::CoreApplication;
use windows::ApplicationModel::{SuspendingDeferral, SuspendingEventArgs};
use windows::Foundation::{EventHandler, TypedEventHandler};
use windows::Graphics::Display::DisplayInformation;
use windows::UI::Core::{
    BackRequestedEventArgs, CharacterReceivedEventArgs, CoreCursor, CoreCursorType, CoreDispatcher,
    CoreDispatcherPriority, CoreProcessEventsOption, CoreWindow, CoreWindowEventArgs, DispatchedHandler, KeyEventArgs,
    PointerEventArgs, SystemNavigationManager, VisibilityChangedEventArgs, WindowSizeChangedEventArgs,
};
use windows::UI::ViewManagement::{ApplicationView, ApplicationViewBoundsMode, InputPane};
use windows::core::{IInspectable, Result};

use crate::alarm::Alarm;
use crate::input::{GAMEPAD_B, Typed, key_of, typed};
use crate::narrator::Narrator;
use crate::stage::Stage;

/// A wait shorter than this is a frame of an animation: it waits for the screen alone.
const NEXT_FRAME: Duration = Duration::from_millis(4);
/// The pace of frames that show nothing, which the screen doesn't take.
const UNSEEN_FRAME: Duration = Duration::from_millis(16);
/// The system's own Back for a press of B comes this soon after it.
const SAME_PRESS: Duration = Duration::from_millis(300);

/// Whether Back now leaves the app: the system does it, so the app must let the press through.
/// The interface sets it after each frame.
#[derive(Clone, Default)]
pub struct BackLeaves(Arc<AtomicBool>);

impl BackLeaves {
    pub fn set(&self, leaves: bool) {
        self.0.store(leaves, Ordering::Relaxed);
    }

    fn get(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Whether the app's first frame is drawn. Its window takes the splash screen's place only then, so
/// nothing blank shows between the two.
#[derive(Clone, Default)]
pub struct FirstFrame(Arc<AtomicBool>);

impl FirstFrame {
    pub fn drawn(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// What the window's handlers, on any thread, leave for the main loop.
#[derive(Default)]
struct Inbox {
    events: Mutex<Vec<PlatformEvent>>,
    /// The system waits for these before it suspends the app.
    suspending: Mutex<Vec<SuspendingDeferral>>,
    hidden: AtomicBool,
}

impl Inbox {
    fn push(&self, event: PlatformEvent) {
        self.events.lock().unwrap_or_else(PoisonError::into_inner).push(event);
    }

    /// The app shows, or is hidden. The system says so for the window and again for the app it
    /// suspends or resumes, and once as the window opens: the loop hears only what changes.
    fn visible(&self, visible: bool) {
        if self.hidden.swap(!visible, Ordering::SeqCst) == visible {
            self.push(PlatformEvent::Visible(visible));
        }
    }

    fn key(&self, key: Key, pressed: bool, repeat: bool, code: i32) {
        self.push(PlatformEvent::Key(KeyEvent { key, pressed, repeat, code }));
    }
}

/// Sends keys to the window from elsewhere: the media controls' buttons.
#[derive(Clone)]
pub struct Keys {
    inbox: Arc<Inbox>,
    waker: Waker,
}

impl Keys {
    /// A press of `key`, down and up.
    pub fn press(&self, key: Key) {
        self.inbox.key(key, true, false, 0);
        self.inbox.key(key, false, false, 0);
        self.waker.wake();
    }
}

/// The app's window, on the thread it belongs to.
pub struct XboxWindow {
    window: CoreWindow,
    dispatcher: CoreDispatcher,
    display: DisplayInformation,
    screen: Rc<Screen>,
    stage: Rc<Stage>,
    inbox: Arc<Inbox>,
    waker: Waker,
    alarm: Alarm,
    back_leaves: BackLeaves,
    narrator: Option<Narrator>,
    first_frame: FirstFrame,
    size: (u32, u32),
    /// A frame was given to the screen since the last wait for it.
    presented: Cell<bool>,
    pointer: Cell<Option<bool>>,
    quit: bool,
}

impl XboxWindow {
    /// Takes over this thread's window, drawing the interface on a surface of its size. The window
    /// is shown with `first_frame`.
    pub fn new(first_frame: FirstFrame) -> Result<XboxWindow> {
        let window = CoreWindow::GetForCurrentThread()?;
        // The whole screen, not the part every TV is sure to show: the interface keeps what must
        // be seen inside that itself.
        let view = ApplicationView::GetForCurrentView()?;
        if let Err(e) = view.SetDesiredBoundsMode(ApplicationViewBoundsMode::UseCoreWindow) {
            log::warn!("the screen's edges stay the system's: {e}");
        }
        let display = DisplayInformation::GetForCurrentView()?;
        let size = pixels(&window, &display)?;
        let screen = Screen::new(size)?;
        let stage = Rc::new(Stage::new(screen.chain().expect("a screen's own swap chain"))?);
        let dispatcher = window.Dispatcher()?;
        let waker = waker(&dispatcher);
        let narrator = Narrator::new(&window).inspect_err(|e| log::warn!("Narrator can't read the app: {e}")).ok();
        let mut made = XboxWindow {
            alarm: Alarm::new(waker.clone()),
            window,
            dispatcher,
            display,
            screen,
            stage,
            inbox: Arc::default(),
            waker,
            back_leaves: BackLeaves::default(),
            narrator,
            first_frame,
            size,
            presented: Cell::new(false),
            pointer: Cell::new(None),
            quit: false,
        };
        made.listen()?;
        Ok(made)
    }

    /// The surface the interface is drawn on.
    pub fn screen(&self) -> Rc<Screen> {
        self.screen.clone()
    }

    /// The screen's layers.
    pub fn stage(&self) -> Rc<Stage> {
        self.stage.clone()
    }

    pub fn back_leaves(&self) -> BackLeaves {
        self.back_leaves.clone()
    }

    /// The way to Narrator, where the system lets the app speak to it.
    pub fn narrator(&self) -> Option<Narrator> {
        self.narrator.clone()
    }

    pub fn keys(&self) -> Keys {
        Keys { inbox: self.inbox.clone(), waker: self.waker.clone() }
    }

    /// Subscribes to the window's events and the app's.
    fn listen(&mut self) -> Result<()> {
        let w = &self.window;
        let last_b = Arc::new(Mutex::new(None::<Instant>));
        {
            let (inbox, leaves, last_b) = (self.inbox.clone(), self.back_leaves.clone(), last_b.clone());
            w.KeyDown(&TypedEventHandler::<CoreWindow, KeyEventArgs>::new(move |_, args| {
                let args = args.ok()?;
                let code = args.VirtualKey()?.0;
                if code == GAMEPAD_B {
                    if leaves.get() {
                        return Ok(());
                    }
                    *last_b.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
                }
                inbox.key(key_of(code), true, args.KeyStatus()?.WasKeyDown, code);
                args.SetHandled(true)
            }))?;
        }
        {
            let inbox = self.inbox.clone();
            w.KeyUp(&TypedEventHandler::<CoreWindow, KeyEventArgs>::new(move |_, args| {
                let args = args.ok()?;
                let code = args.VirtualKey()?.0;
                inbox.key(key_of(code), false, false, code);
                Ok(())
            }))?;
        }
        {
            let inbox = self.inbox.clone();
            w.CharacterReceived(&TypedEventHandler::<CoreWindow, CharacterReceivedEventArgs>::new(move |_, args| {
                match typed(args.ok()?.KeyCode()?) {
                    Some(Typed::Digit(d)) => {
                        inbox.key(Key::Digit(d), true, false, 0);
                        inbox.key(Key::Digit(d), false, false, 0);
                    }
                    Some(Typed::Char(c)) => inbox.push(PlatformEvent::Text(c.into())),
                    None => {}
                }
                Ok(())
            }))?;
        }
        {
            let (inbox, leaves) = (self.inbox.clone(), self.back_leaves.clone());
            SystemNavigationManager::GetForCurrentView()?.BackRequested(
                &EventHandler::<BackRequestedEventArgs>::new(move |_, args| {
                    let args = args.ok()?;
                    let known = last_b
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .is_some_and(|at| at.elapsed() < SAME_PRESS);
                    if known {
                        return args.SetHandled(true);
                    }
                    if leaves.get() {
                        return Ok(());
                    }
                    inbox.key(Key::Back, true, false, 0);
                    inbox.key(Key::Back, false, false, 0);
                    args.SetHandled(true)
                }),
            )?;
        }
        self.listen_pointer()?;
        {
            // The size is asked for at the next wait, on this thread.
            let waker = self.waker.clone();
            w.SizeChanged(&TypedEventHandler::<CoreWindow, WindowSizeChangedEventArgs>::new(move |_, _| {
                waker.wake();
                Ok(())
            }))?;
            let waker = self.waker.clone();
            self.display.DpiChanged(&TypedEventHandler::<DisplayInformation, IInspectable>::new(move |_, _| {
                waker.wake();
                Ok(())
            }))?;
        }
        {
            let inbox = self.inbox.clone();
            w.VisibilityChanged(&TypedEventHandler::<CoreWindow, VisibilityChangedEventArgs>::new(move |_, args| {
                inbox.visible(args.ok()?.Visible()?);
                Ok(())
            }))?;
            let inbox = self.inbox.clone();
            w.Closed(&TypedEventHandler::<CoreWindow, CoreWindowEventArgs>::new(move |_, _| {
                inbox.push(PlatformEvent::Quit);
                Ok(())
            }))?;
        }
        let (inbox, waker) = (self.inbox.clone(), self.waker.clone());
        CoreApplication::Suspending(&EventHandler::<SuspendingEventArgs>::new(move |_, args| {
            let deferral = args.ok()?.SuspendingOperation()?.GetDeferral()?;
            inbox.suspending.lock().unwrap_or_else(PoisonError::into_inner).push(deferral);
            inbox.visible(false);
            waker.wake();
            Ok(())
        }))?;
        let (inbox, waker) = (self.inbox.clone(), self.waker.clone());
        CoreApplication::Resuming(&EventHandler::<IInspectable>::new(move |_, _| {
            inbox.visible(true);
            waker.wake();
            Ok(())
        }))?;
        Ok(())
    }

    /// A mouse, on a console that has one plugged in or on a computer.
    fn listen_pointer(&self) -> Result<()> {
        let scale = self.display.RawPixelsPerViewPixel()? as f32;
        let w = &self.window;
        let at = move |args: &PointerEventArgs| -> Result<PlatformEvent> {
            let p = args.CurrentPoint()?.Position()?;
            Ok(PlatformEvent::Pointer(PointerEvent::Moved(Point::new(p.X * scale, p.Y * scale))))
        };
        let inbox = self.inbox.clone();
        w.PointerMoved(&TypedEventHandler::<CoreWindow, PointerEventArgs>::new(move |_, args| {
            inbox.push(at(args.ok()?)?);
            Ok(())
        }))?;
        for pressed in [true, false] {
            let inbox = self.inbox.clone();
            let handler = TypedEventHandler::<CoreWindow, PointerEventArgs>::new(move |_, args| {
                inbox.push(at(args.ok()?)?);
                inbox.push(PlatformEvent::Pointer(PointerEvent::Button { pressed }));
                Ok(())
            });
            if pressed {
                w.PointerPressed(&handler)?
            } else {
                w.PointerReleased(&handler)?
            };
        }
        let inbox = self.inbox.clone();
        w.PointerWheelChanged(&TypedEventHandler::<CoreWindow, PointerEventArgs>::new(move |_, args| {
            let turned = args.ok()?.CurrentPoint()?.Properties()?.MouseWheelDelta()?;
            inbox.push(PlatformEvent::Pointer(PointerEvent::Wheel(turned as f32 / 120.0)));
            Ok(())
        }))?;
        let inbox = self.inbox.clone();
        w.PointerExited(&TypedEventHandler::<CoreWindow, PointerEventArgs>::new(move |_, _| {
            inbox.push(PlatformEvent::Pointer(PointerEvent::Hidden));
            Ok(())
        }))?;
        Ok(())
    }

    fn process(&self, option: CoreProcessEventsOption) {
        if let Err(e) = self.dispatcher.ProcessEvents(option) {
            log::warn!("the window's events: {e}");
        }
    }

    fn waiting(&self) -> bool {
        !self.inbox.events.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
    }

    /// The app is hidden and the frame that says so is drawn: the system may suspend it.
    fn let_suspend(&self) {
        let waiting = std::mem::take(&mut *self.inbox.suspending.lock().unwrap_or_else(PoisonError::into_inner));
        if waiting.is_empty() {
            return;
        }
        self.screen.trim();
        for deferral in waiting {
            let _ = deferral.Complete();
        }
    }
}

impl Platform for XboxWindow {
    fn surface_size(&self) -> (u32, u32) {
        self.size
    }

    fn wait_events(&mut self, timeout: Option<Duration>, out: &mut Vec<PlatformEvent>) {
        // The frame that followed the news of a suspension is drawn by now.
        self.let_suspend();
        let animating = timeout.is_some_and(|t| t < NEXT_FRAME);
        let shown = self.presented.replace(false);
        if animating && shown {
            // Input is collected after the wait, so the frame starts from the newest.
            self.screen.wait();
        }
        self.process(CoreProcessEventsOption::ProcessAllIfPresent);
        let wait = match timeout {
            _ if self.quit || self.waiting() => None,
            Some(_) if animating => (!shown).then_some(Some(UNSEEN_FRAME)),
            other => Some(other),
        };
        if let Some(limit) = wait {
            self.alarm.set(limit.and_then(|t| Instant::now().checked_add(t)));
            self.process(CoreProcessEventsOption::ProcessOneAndAllPending);
            self.alarm.set(None);
        }
        if !animating && shown {
            self.screen.wait();
        }
        match pixels(&self.window, &self.display) {
            Ok(size) if size != self.size => {
                self.size = size;
                out.push(PlatformEvent::Resized(size.0, size.1));
            }
            _ => {}
        }
        out.append(&mut self.inbox.events.lock().unwrap_or_else(PoisonError::into_inner));
        if self.quit {
            out.push(PlatformEvent::Quit);
        }
    }

    fn present(&mut self) {
        let shows = self.screen.shows();
        // Hidden once a frame without anything replaced what it showed, and shown again before
        // the next frame that has something.
        if shows {
            let _ = self.stage.show_interface(true);
        }
        if shows || self.stage.interface_shown() {
            match self.screen.present() {
                Ok(()) => self.presented.set(true),
                Err(e) => {
                    // The GPU was reset: nothing drawn with it is left, so the app ends.
                    log::error!("the screen is gone: {e}");
                    self.quit = true;
                }
            }
        }
        if !shows {
            let _ = self.stage.show_interface(false);
        }
        if !self.first_frame.0.swap(true, Ordering::Relaxed)
            && let Err(e) = self.window.Activate()
        {
            log::error!("the window doesn't show: {e}");
        }
    }

    fn waker(&self) -> Waker {
        self.waker.clone()
    }

    fn set_pointer_visible(&mut self, visible: bool) {
        if self.pointer.replace(Some(visible)) == Some(visible) {
            return;
        }
        let cursor = if visible { CoreCursor::CreateCursor(CoreCursorType::Arrow, 0).ok() } else { None };
        let _ = self.window.SetPointerCursor(cursor.as_ref());
    }

    fn video_window(&mut self) -> Option<&mut dyn VideoWindow> {
        None
    }

    fn show_keyboard(&mut self) {
        match InputPane::GetForCurrentView().and_then(|pane| pane.TryShow()) {
            Ok(true) => {}
            Ok(false) => log::info!("the system shows no keyboard"),
            Err(e) => log::warn!("the system's keyboard: {e}"),
        }
    }

    fn quit(&mut self) {
        self.quit = true;
    }

    fn read_frame(&mut self) -> RgbaImage {
        self.screen.read().unwrap_or_else(|e| {
            log::warn!("the frame wasn't read: {e}");
            RgbaImage::new(self.size.0, self.size.1)
        })
    }
}

/// The window's size in the screen's own pixels: 1920×1080 on a console, whatever the TV.
fn pixels(window: &CoreWindow, display: &DisplayInformation) -> Result<(u32, u32)> {
    let (bounds, scale) = (window.Bounds()?, display.RawPixelsPerViewPixel()?);
    let px = |dp: f32| ((f64::from(dp) * scale).round() as u32).max(1);
    Ok((px(bounds.Width), px(bounds.Height)))
}

/// Wakes the window's wait from any thread, once however often it is asked before it wakes.
fn waker(dispatcher: &CoreDispatcher) -> Waker {
    let (dispatcher, pending) = (dispatcher.clone(), Arc::new(AtomicBool::new(false)));
    Waker::new(move || {
        if pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let woken = pending.clone();
        let handler = DispatchedHandler::new(move || {
            woken.store(false, Ordering::Release);
            Ok(())
        });
        if dispatcher.RunAsync(CoreDispatcherPriority::Normal, &handler).is_err() {
            pending.store(false, Ordering::Release);
        }
    })
}
