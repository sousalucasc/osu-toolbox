//! GPUI draws Windows with Direct3D 11 and takes no texture of another
//! device. So the picture is a layer of the window of its own, drawn with
//! wgpu on Direct3D 12, that Windows puts between GPUI's screen and what is
//! drawn over it. GPUI redraws nothing for a new picture.

use std::error::Error;
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use gpui_kit::{
    point, size, Bounds, CompositionSurfaceId, DevicePixels, Pixels, Window,
    WindowCompositionSurface,
};
use windows::core::{IUnknown, Interface};
use windows::Win32::Graphics::DirectComposition::IDCompositionVisual;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

use super::pipelines::Pipelines;
use super::SetUp;

/// The layer is a rectangle of its own that GPUI doesn't cut.
pub const CUTS_CORNERS: bool = true;

/// What Windows always takes from a layer.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// The GPU, shared by every preview of the process.
#[derive(Clone)]
struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: Pipelines,
    /// The GPU went away or refused something. It is not used again.
    lost: Arc<AtomicBool>,
}

/// Opening the GPU takes long enough to be felt, so it is done on a thread.
enum Opening {
    NotAsked,
    Going,
    Done(Option<Gpu>),
}

static GPU: Mutex<Opening> = Mutex::new(Opening::NotAsked);

/// The GPU, once it is open. A lost one is opened again.
fn gpu() -> SetUp<Gpu> {
    let mut opening = GPU.lock().unwrap_or_else(PoisonError::into_inner);
    match &*opening {
        Opening::Done(Some(gpu)) if !gpu.is_lost() => return SetUp::Done(gpu.clone()),
        Opening::Done(None) => return SetUp::Failed,
        Opening::Going => return SetUp::NotYet,
        Opening::NotAsked | Opening::Done(Some(_)) => {}
    }
    *opening = Opening::Going;
    std::thread::spawn(|| {
        let gpu = std::panic::catch_unwind(Gpu::open).unwrap_or_else(|_| Err("it panicked".into()));
        if let Err(error) = &gpu {
            eprintln!("The skin preview stays on the CPU: {error}");
        }
        *GPU.lock().unwrap_or_else(PoisonError::into_inner) = Opening::Done(gpu.ok());
    });
    SetUp::NotYet
}

impl Gpu {
    fn open() -> Result<Self, Box<dyn Error>> {
        let mut options = wgpu::InstanceDescriptor::new_without_display_handle();
        options.backends = wgpu::Backends::DX12;
        // Comes with Windows. By default wgpu would look for another one in
        // the folders of PATH.
        options.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        // The pictures already come at the pace of the screen, and waiting
        // here would stop the whole window.
        options.backend_options.dx12.latency_waitable_object =
            wgpu::Dx12UseFrameLatencyWaitableObject::DontWait;
        let instance = wgpu::Instance::new(options);
        let adapter = choose_adapter(&instance).ok_or("no GPU")?;
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("skin preview"),
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))?;
        let lost = Arc::new(AtomicBool::new(false));
        let on_lost = lost.clone();
        device.set_device_lost_callback(move |_, _| on_lost.store(true, Ordering::Relaxed));
        // wgpu ends the app at an error unless it is told what else to do.
        let on_error = lost.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            eprintln!("The skin preview's GPU failed: {error}");
            on_error.store(true, Ordering::Relaxed);
        }));
        let pipelines = Pipelines::new(&device, FORMAT);
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            pipelines,
            lost,
        })
    }

    fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

/// The GPU that GPUI draws with, the first one Windows lists, so that a
/// laptop doesn't wake its second one. `None` if only the CPU can stand in for
/// one, as our own painter is faster.
fn choose_adapter(instance: &wgpu::Instance) -> Option<wgpu::Adapter> {
    let mut adapters = block_on(instance.enumerate_adapters(wgpu::Backends::DX12));
    adapters.retain(|adapter| adapter.get_info().device_type != wgpu::DeviceType::Cpu);
    let first = first_listed_gpu();
    let same = adapters.iter().position(|adapter| {
        let info = adapter.get_info();
        first == Some((info.vendor, info.device))
    });
    (!adapters.is_empty()).then(|| adapters.swap_remove(same.unwrap_or(0)))
}

/// The maker and model of the first GPU Windows lists.
fn first_listed_gpu() -> Option<(u32, u32)> {
    // SAFETY: plain calls with no pointers of ours; the results are checked.
    let description = unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        factory.EnumAdapters1(0).ok()?.GetDesc1().ok()?
    };
    Some((description.VendorId, description.DeviceId))
}

/// wgpu's requests on a desktop resolve without waiting on anything else.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::yield_now();
    }
}

pub struct Screen {
    gpu: Gpu,
    /// Only while the preview is in the window: with a layer, GPUI has to
    /// draw what goes over it apart.
    layer: Option<Layer>,
}

/// The picture's own layer of the window.
struct Layer {
    /// Before `place`, which it draws into.
    surface: wgpu::Surface<'static>,
    place: WindowCompositionSurface,
    /// GPUI's layer above this one.
    above: CompositionSurfaceId,
    size: Option<(usize, usize)>,
    /// GPUI replaced the layer after losing its own GPU.
    replaced: Arc<AtomicBool>,
}

impl Screen {
    /// Fails where the window has no layers, such as in tests or without
    /// DirectComposition, and where there is no GPU.
    pub fn open(window: &Window) -> SetUp<(Self, Pipelines)> {
        if window.enable_window_composition().is_err() {
            return SetUp::Failed;
        }
        match gpu() {
            SetUp::Done(gpu) => {
                let pipelines = gpu.pipelines.clone();
                SetUp::Done((Self { gpu, layer: None }, pipelines))
            }
            SetUp::NotYet => SetUp::NotYet,
            SetUp::Failed => SetUp::Failed,
        }
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.gpu.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.gpu.queue
    }

    pub fn is_lost(&self) -> bool {
        self.gpu.is_lost()
    }

    /// The size of the picture drawn last.
    pub fn size(&self) -> Option<(usize, usize)> {
        self.layer.as_ref()?.size
    }

    /// GPUI's layer over the picture, for what has to be seen on top of it.
    pub fn above(&self) -> Option<CompositionSurfaceId> {
        self.layer.as_ref().map(|layer| layer.above)
    }

    /// Shows what `draw` draws, without GPUI redrawing the window.
    pub fn show(
        &mut self,
        window: &mut Window,
        wanted: (usize, usize),
        draw: impl FnOnce(&wgpu::TextureView),
    ) -> Result<(), Box<dyn Error>> {
        if self.layer.as_ref().is_some_and(Layer::is_replaced) {
            self.close(window);
        }
        if self.layer.is_none() {
            self.layer = Some(Layer::new(&self.gpu, window)?);
        }
        let Some(layer) = &mut self.layer else {
            return Ok(());
        };
        if layer.size != Some(wanted) {
            layer.resize(&self.gpu, wanted)?;
        }
        use wgpu::CurrentSurfaceTexture::{Occluded, Outdated, Suboptimal, Success, Timeout};
        let texture = match layer.surface.get_current_texture() {
            Success(texture) | Suboptimal(texture) => texture,
            // The next picture tries again.
            Timeout | Occluded => return Ok(()),
            Outdated => {
                layer.size = None;
                return Ok(());
            }
            other => return Err(format!("no picture to draw into: {other:?}").into()),
        };
        draw(&texture.texture.create_view(&Default::default()));
        self.gpu.queue.present(texture);
        // Also what makes Windows take in a new layer.
        layer.place.platform_surface()?.set_visible(true)?;
        Ok(())
    }

    /// Puts the picture in its place. To be called while GPUI paints.
    pub fn place(
        &mut self,
        window: &mut Window,
        bounds: Bounds<Pixels>,
    ) -> Result<(), Box<dyn Error>> {
        let Some((layer, (width, height))) = self.layer.as_ref().zip(self.size()) else {
            return Ok(());
        };
        let scale = window.scale_factor();
        let pixels = |length: Pixels| DevicePixels((f32::from(length) * scale).round() as i32);
        layer.place.platform_surface()?.set_bounds(Bounds {
            origin: point(pixels(bounds.origin.x), pixels(bounds.origin.y)),
            // A picture for the size before doesn't reach over its box.
            size: size(
                pixels(bounds.size.width).min(DevicePixels(width as i32)),
                pixels(bounds.size.height).min(DevicePixels(height as i32)),
            ),
        })?;
        Ok(())
    }

    /// Takes the picture off the window at once.
    pub fn hide(&self) {
        if let Some(layer) = &self.layer {
            layer.hide();
        }
    }

    /// Gives the layer back to the window, which draws as one again.
    pub fn close(&mut self, window: &Window) {
        let Some(layer) = self.layer.take() else {
            return;
        };
        layer.hide();
        let id = layer.place.id();
        drop(layer);
        let removed = window
            .enable_window_composition()
            .and_then(|layers| layers.remove_surface(id));
        if let Err(error) = removed {
            eprintln!("Could not remove the skin preview's layer: {error}");
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.hide();
    }
}

impl Layer {
    fn new(gpu: &Gpu, window: &Window) -> Result<Self, Box<dyn Error>> {
        let layers = window.enable_window_composition()?;
        let place = layers.create_native_surface()?;
        match Self::on(gpu, &place, layers.overlay_surface()) {
            Ok(layer) => Ok(layer),
            Err(error) => {
                layers.remove_surface(place.id())?;
                Err(error)
            }
        }
    }

    fn on(
        gpu: &Gpu,
        place: &WindowCompositionSurface,
        above: CompositionSurfaceId,
    ) -> Result<Self, Box<dyn Error>> {
        let platform = place.platform_surface()?;
        // Until there is a picture in it.
        platform.set_visible(false)?;
        let replaced = Arc::new(AtomicBool::new(false));
        let on_replaced = replaced.clone();
        platform.set_compositor_recreated_callback(std::rc::Rc::new(move |_| {
            on_replaced.store(true, Ordering::Relaxed);
            Ok(())
        }))?;
        let handle = platform.platform_handle()?;
        let unknown = handle
            .downcast::<IUnknown>()
            .map_err(|_| "the layer is not a DirectComposition visual")?;
        let visual: IDCompositionVisual = unknown.cast()?;
        let target = wgpu::SurfaceTargetUnsafe::CompositionVisual(visual.as_raw());
        // SAFETY: `visual` is alive during the call, and wgpu keeps a
        // reference of its own to it.
        let surface = unsafe { gpu.instance.create_surface_unsafe(target)? };
        Ok(Self {
            surface,
            place: place.clone(),
            above,
            size: None,
            replaced,
        })
    }

    fn is_replaced(&self) -> bool {
        self.replaced.load(Ordering::Relaxed)
    }

    fn resize(&mut self, gpu: &Gpu, (width, height): (usize, usize)) -> Result<(), Box<dyn Error>> {
        let mut config = self
            .surface
            .get_default_config(&gpu.adapter, width as u32, height as u32)
            .ok_or("the GPU can't show pictures in a layer")?;
        config.format = FORMAT;
        config.view_formats = Vec::new();
        // The newest picture is the one shown, and nothing waits for it.
        config.present_mode = wgpu::PresentMode::Mailbox;
        // For the rounded corners.
        config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
        self.surface.configure(&gpu.device, &config);
        self.size = Some((width, height));
        Ok(())
    }

    fn hide(&self) {
        let hidden = self
            .place
            .platform_surface()
            .and_then(|platform| platform.set_visible(false));
        if let Err(error) = hidden {
            eprintln!("Could not hide the skin preview's layer: {error}");
        }
    }
}
