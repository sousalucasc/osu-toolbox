//! Opens our own GPU on Windows, once for the whole app.

use std::error::Error;
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use ::windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

use super::super::super::pipelines::Pipelines;
use super::super::super::GpuSetup;
use super::{CUTS_CORNERS, FORMAT};

/// The GPU, shared by every preview of the process.
#[derive(Clone)]
pub struct SharedGpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub pipelines: Pipelines,
    /// The GPU went away or refused something. It is not used again.
    lost: Arc<AtomicBool>,
}

/// Opening the GPU takes long enough to be felt, so it is done on a thread.
enum SharedGpuState {
    NotAsked,
    Opening,
    Opened(SharedGpu),
    Unavailable,
}

static SHARED_GPU: Mutex<SharedGpuState> = Mutex::new(SharedGpuState::NotAsked);

/// The GPU, once it is open. A lost one is opened again.
pub fn shared_gpu_or_start_opening() -> GpuSetup<SharedGpu> {
    let mut state = SHARED_GPU.lock().unwrap_or_else(PoisonError::into_inner);
    match &*state {
        SharedGpuState::Opened(gpu) if !gpu.is_lost() => return GpuSetup::Ready(gpu.clone()),
        SharedGpuState::Unavailable => return GpuSetup::Unavailable,
        SharedGpuState::Opening => return GpuSetup::Opening,
        SharedGpuState::NotAsked | SharedGpuState::Opened(_) => {}
    }
    *state = SharedGpuState::Opening;
    std::thread::spawn(|| {
        // A panic would leave it "opening" forever.
        let gpu =
            std::panic::catch_unwind(SharedGpu::open).unwrap_or_else(|_| Err("it panicked".into()));
        let opened = match gpu {
            Ok(gpu) => SharedGpuState::Opened(gpu),
            Err(error) => {
                eprintln!("The skin preview stays on the CPU: {error}");
                SharedGpuState::Unavailable
            }
        };
        *SHARED_GPU.lock().unwrap_or_else(PoisonError::into_inner) = opened;
    });
    GpuSetup::Opening
}

impl SharedGpu {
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
        let pipelines = Pipelines::new(&device, FORMAT, CUTS_CORNERS);
        // wgpu tells the handlers above about a refused shader, not us. Handing
        // out that GPU would have it opened again and again.
        if lost.load(Ordering::Relaxed) {
            return Err("it refused what the preview draws with".into());
        }
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            pipelines,
            lost,
        })
    }

    pub fn is_lost(&self) -> bool {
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
    if adapters.is_empty() {
        return None;
    }
    let same = same.unwrap_or_else(|| {
        eprintln!("Could not tell which GPU draws the window, the skin preview uses the first one");
        0
    });
    Some(adapters.swap_remove(same))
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
