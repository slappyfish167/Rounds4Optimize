//! wgpu device setup: windowed or headless.

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub timestamps: bool,
}

#[derive(Debug)]
pub struct GpuError(pub String);

impl std::fmt::Display for GpuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GpuError {}

static ADAPTER_CHOICE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Pick the GPU for this process (`--adapter`): `low-power` (usually the integrated
/// GPU), `high-performance` (the default), or part of an adapter's name, e.g. `radeon`.
/// Falls back to the `STACKSHOT_ADAPTER` environment variable. Call before `Gpu::new`.
pub fn set_adapter_choice(choice: String) {
    let _ = ADAPTER_CHOICE.set(choice);
}

fn adapter_choice() -> Option<String> {
    ADAPTER_CHOICE.get().cloned().or_else(|| std::env::var("STACKSHOT_ADAPTER").ok()).filter(|c| !c.trim().is_empty())
}

impl Gpu {
    pub fn instance(display: Option<Box<dyn wgpu::wgt::WgpuHasDisplayHandle>>) -> wgpu::Instance {
        let desc = match display {
            Some(d) => wgpu::InstanceDescriptor::new_with_display_handle_from_env(d),
            None => wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        };
        wgpu::Instance::new(desc)
    }

    /// Create a device, optionally compatible with `surface`.
    pub async fn new(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<Self, GpuError> {
        let choice = adapter_choice().map(|c| c.trim().to_lowercase());
        let power_preference = match choice.as_deref() {
            Some("low-power" | "low" | "integrated") => wgpu::PowerPreference::LowPower,
            _ => wgpu::PowerPreference::HighPerformance,
        };
        let by_name = choice.filter(|c| !matches!(c.as_str(), "low-power" | "low" | "integrated" | "high-performance" | "high"));
        let adapter = if let Some(name) = by_name {
            let all = instance.enumerate_adapters(wgpu::Backends::all()).await;
            let names: Vec<String> = all.iter().map(|a| format!("{} ({:?})", a.get_info().name, a.get_info().backend)).collect();
            all.into_iter()
                .find(|a| a.get_info().name.to_lowercase().contains(&name) && surface.is_none_or(|s| a.is_surface_supported(s)))
                .ok_or_else(|| GpuError(format!("no GPU adapter matches {name:?}; available: {}", names.join(", "))))?
        } else {
            instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference,
                    force_fallback_adapter: false,
                    compatible_surface: surface,
                    ..Default::default()
                })
                .await
                .map_err(|e| GpuError(format!("no suitable GPU adapter: {e}")))?
        };
        let timestamps = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let mut required_features = wgpu::Features::empty();
        if timestamps {
            required_features |= wgpu::Features::TIMESTAMP_QUERY;
        }
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("stackshot"),
                required_features,
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::Performance,
                ..Default::default()
            })
            .await
            .map_err(|e| GpuError(format!("request_device failed: {e}")))?;
        Ok(Self { instance, adapter, device, queue, timestamps })
    }

    pub fn adapter_name(&self) -> String {
        let i = self.adapter.get_info();
        format!("{} ({:?})", i.name, i.backend)
    }
}

/// Window surface + its configuration.
pub struct WindowSurface {
    pub surface: wgpu::Surface<'static>,
    pub config: wgpu::SurfaceConfiguration,
}

impl WindowSurface {
    pub fn create(instance: &wgpu::Instance, target: impl Into<wgpu::SurfaceTarget<'static>>) -> Result<wgpu::Surface<'static>, GpuError> {
        instance.create_surface(target).map_err(|e| GpuError(format!("create_surface: {e}")))
    }

    pub fn configure(gpu: &Gpu, surface: wgpu::Surface<'static>, w: u32, h: u32, vsync: bool) -> Result<Self, GpuError> {
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| GpuError("surface has no formats".into()))?;
        let present_mode = if vsync {
            wgpu::PresentMode::AutoVsync
        } else if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
            wgpu::PresentMode::Immediate
        } else if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        let mut config = surface
            .get_default_config(&gpu.adapter, w.max(1), h.max(1))
            .ok_or_else(|| GpuError("surface not supported by adapter".into()))?;
        config.format = format;
        config.present_mode = present_mode;
        config.desired_maximum_frame_latency = 2;
        surface.configure(&gpu.device, &config);
        Ok(Self { surface, config })
    }

    pub fn resize(&mut self, gpu: &Gpu, w: u32, h: u32) {
        self.config.width = w.max(1);
        self.config.height = h.max(1);
        self.surface.configure(&gpu.device, &self.config);
    }
}
