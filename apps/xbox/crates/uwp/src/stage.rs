//! What Windows composes on the screen: black, the video's picture, then the interface over it.

use std::cell::Cell;

use pley_base::{CANVAS, Rect};
use windows::UI::Color;
use windows::UI::Composition::{CompositionTarget, Compositor, ContainerVisual, SpriteVisual};
use windows::Win32::Graphics::Dxgi::IDXGISwapChain2;
use windows::Win32::System::WinRT::Composition::ICompositorInterop;
use windows::core::{Interface, Result};
use windows_numerics::{Vector2, Vector3};

/// The whole of what holds a visual.
const ALL: Vector2 = Vector2 { X: 1.0, Y: 1.0 };

/// The screen's layers. The thread of the window uses it.
pub struct Stage {
    compositor: Compositor,
    /// Holds the tree on the window; gone, nothing shows.
    _target: CompositionTarget,
    back: SpriteVisual,
    video: SpriteVisual,
    interface: SpriteVisual,
    interface_shows: Cell<bool>,
}

impl Stage {
    /// The layers of this thread's window, the interface's drawn by `chain`.
    pub fn new(chain: &IDXGISwapChain2) -> Result<Stage> {
        let compositor = Compositor::new()?;
        let root: ContainerVisual = compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(ALL)?;
        let back = compositor.CreateSpriteVisual()?;
        back.SetRelativeSizeAdjustment(ALL)?;
        back.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: 255, R: 0, G: 0, B: 0 })?)?;
        back.SetIsVisible(false)?;
        let video = compositor.CreateSpriteVisual()?;
        video.SetRelativeSizeAdjustment(ALL)?;
        video.SetIsVisible(false)?;
        let interface = compositor.CreateSpriteVisual()?;
        interface.SetRelativeSizeAdjustment(ALL)?;
        // SAFETY: a swap chain made for composition.
        let surface = unsafe { compositor.cast::<ICompositorInterop>()?.CreateCompositionSurfaceForSwapChain(chain)? };
        interface.SetBrush(&compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
        let layers = root.Children()?;
        layers.InsertAtTop(&back)?;
        layers.InsertAtTop(&video)?;
        layers.InsertAtTop(&interface)?;
        let target = compositor.CreateTargetForCurrentView()?;
        target.SetRoot(&root)?;
        Ok(Stage { compositor, _target: target, back, video, interface, interface_shows: Cell::new(true) })
    }

    pub fn compositor(&self) -> &Compositor {
        &self.compositor
    }

    /// The layer the player puts its picture on.
    pub fn video(&self) -> &SpriteVisual {
        &self.video
    }

    /// Shows or hides the video and the black around it.
    pub fn show_video(&self, on: bool) -> Result<()> {
        self.back.SetIsVisible(on)?;
        self.video.SetIsVisible(on)
    }

    /// Puts the video's picture at `rect`, in dp of the 960×540 canvas.
    pub fn place_video(&self, rect: Rect) -> Result<()> {
        self.video.SetRelativeOffsetAdjustment(Vector3 { X: rect.x / CANVAS.w, Y: rect.y / CANVAS.h, Z: 0.0 })?;
        self.video.SetRelativeSizeAdjustment(Vector2 { X: rect.w / CANVAS.w, Y: rect.h / CANVAS.h })
    }

    /// Whether the interface has anything to show. Without it, a video playing alone is the only
    /// layer, and the console can send it to the display without composing.
    pub fn show_interface(&self, on: bool) -> Result<()> {
        if self.interface_shows.replace(on) != on {
            self.interface.SetIsVisible(on)?;
        }
        Ok(())
    }

    pub fn interface_shown(&self) -> bool {
        self.interface_shows.get()
    }
}
