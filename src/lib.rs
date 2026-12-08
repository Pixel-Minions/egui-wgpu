//! This crates provides bindings between [`egui`](https://github.com/emilk/egui) and [wgpu](https://crates.io/crates/wgpu).
//!
//! If you're targeting WebGL you also need to turn on the
//! `webgl` feature of the `wgpu` crate:
//!
//! ```toml
//! # Enable both WebGL and WebGPU backends on web.
//! wgpu = { version = "*", features = ["webgpu", "webgl"] }
//! ```
//!
//! You can control whether WebGL or WebGPU will be picked at runtime by configuring
//! [`WgpuConfiguration::wgpu_setup`].
//! The default is to prefer WebGPU and fall back on WebGL.
//!
//! ## Feature flags
#![doc = document_features::document_features!()]
//!

pub use wgpu;

/// Low-level painting of [`egui`](https://github.com/emilk/egui) on [`wgpu`].
mod renderer;

mod setup;

pub use renderer::*;
pub use setup::{
    EguiDisplayHandle, NativeAdapterSelectorMethod, WgpuSetup, WgpuSetupCreateNew,
    WgpuSetupExisting,
};

/// Helpers for capturing screenshots of the UI.
#[cfg(feature = "capture")]
pub mod capture;

/// Module for painting [`egui`](https://github.com/emilk/egui) with [`wgpu`] on [`winit`].
#[cfg(feature = "winit")]
pub mod winit;

use std::sync::Arc;

use epaint::mutex::RwLock;

/// An error produced by egui-wgpu.
#[derive(thiserror::Error, Debug)]
pub enum WgpuError {
    #[error(transparent)]
    RequestAdapterError(#[from] wgpu::RequestAdapterError),

    #[error("Adapter selection failed: {0}")]
    CustomNativeAdapterSelectionError(String),

    #[error("There was no valid format for the surface at all.")]
    NoSurfaceFormatsAvailable,

    #[error(transparent)]
    RequestDeviceError(#[from] wgpu::RequestDeviceError),

    #[error(transparent)]
    CreateSurfaceError(#[from] wgpu::CreateSurfaceError),

    #[cfg(feature = "winit")]
    #[error(transparent)]
    HandleError(#[from] ::winit::raw_window_handle::HandleError),
}

/// Runtime-mutable subset of [`WgpuConfiguration`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceConfig {
    /// Present mode used for the primary surface.
    pub present_mode: wgpu::PresentMode,

    /// Desired maximum number of frames that the presentation engine should queue in advance.
    ///
    /// Use `1` for low-latency, and `2` for high-throughput.
    ///
    /// See [`wgpu::SurfaceConfiguration::desired_maximum_frame_latency`] for details.
    ///
    /// `None` => Let `wgpu` pick a default (currently `2`).
    pub desired_maximum_frame_latency: Option<u32>,
}

impl SurfaceConfig {
    /// Good default for GUIs with very little (or no) extra GPU work.
    pub const LOW_LATENCY: Self = Self {
        present_mode: wgpu::PresentMode::AutoVsync,

        desired_maximum_frame_latency: if cfg!(target_os = "ios") {
            None // The default is good on iOS, while `Some(1)` cuts FPS in half
        } else {
            Some(1)
        },
    };

    /// Good default for GUIs with a lot of extra GPU work,
    /// or that want to prioritize smoothness over latency.
    pub const HIGH_THROUGHPUT: Self = Self {
        present_mode: wgpu::PresentMode::AutoVsync,
        desired_maximum_frame_latency: Some(2), // High-throughput.
    };
}

/// Access to the render state for egui.
#[derive(Clone)]
pub struct RenderState {
    /// Wgpu adapter used for rendering.
    pub adapter: wgpu::Adapter,

    /// All the available adapters.
    ///
    /// This is not available on web.
    /// On web, we always select WebGPU is available, then fall back to WebGL if not.
    #[cfg(not(target_arch = "wasm32"))]
    pub available_adapters: Vec<wgpu::Adapter>,

    /// Wgpu instance used for creating surfaces and adapters.
    pub instance: wgpu::Instance,

    /// Wgpu device used for rendering, created from the adapter.
    pub device: wgpu::Device,

    /// Wgpu queue used for rendering, created from the adapter.
    pub queue: wgpu::Queue,

    /// The target texture format used for presenting to the window.
    ///
    /// What egui's renderer, and every pipeline drawn in egui's render pass, is built for:
    /// in recon's fork, the layer's format when egui is drawn into a layer
    /// ([`Self::layered`]), else the surface's.
    pub target_format: wgpu::TextureFormat,

    /// The format the window's surface is configured with (recon's fork): equal to
    /// [`Self::target_format`] unless egui is drawn into a layer.
    pub surface_format: wgpu::TextureFormat,

    /// The colour space the window's surface is configured with (recon's fork):
    /// [`wgpu::SurfaceColorSpace::Auto`] unless [`WgpuConfiguration::surface_format`] chose.
    pub target_color_space: wgpu::SurfaceColorSpace,

    /// Whether egui is drawn into a layer of [`Self::target_format`], cleared to transparent,
    /// which the application's presenter lays onto the surface (recon's fork): what
    /// [`SurfaceChoice::layer`] asks, when a presenter is given.
    pub layered: bool,

    /// Egui renderer responsible for drawing the UI.
    pub renderer: Arc<RwLock<Renderer>>,
}

async fn request_adapter(
    instance: &wgpu::Instance,
    power_preference: wgpu::PowerPreference,
    compatible_surface: Option<&wgpu::Surface<'_>>,
    available_adapters: &[wgpu::Adapter],
) -> Result<wgpu::Adapter, WgpuError> {
    profiling::function_scope!();

    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference,
            compatible_surface,
            // We don't expose this as an option right now since it's fairly rarely useful:
            // * only has an effect on native
            // * fails if there's no software rasterizer available
            // * can achieve the same with `native_adapter_selector`
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        })
        .await
        .inspect_err(|_err| {
            if cfg!(target_arch = "wasm32") {
                // Nothing to add here
            } else if available_adapters.is_empty() {
                if std::env::var("DYLD_LIBRARY_PATH").is_ok() {
                    // DYLD_LIBRARY_PATH can sometimes lead to loading dylibs that cause
                    // us to find zero adapters. Very strange.
                    // I don't want to debug this again.
                    // See https://github.com/rerun-io/rerun/issues/11351 for more
                    log::warn!(
                        "No wgpu adapter found. This could be because DYLD_LIBRARY_PATH causes dylibs to be loaded that interfere with Metal device creation. Try restarting with DYLD_LIBRARY_PATH=''"
                    );
                } else {
                    log::info!("No wgpu adapter found");
                }
            } else if available_adapters.len() == 1 {
                log::info!(
                    "The only available wgpu adapter was not suitable: {}",
                    adapter_info_summary(&available_adapters[0].get_info())
                );
            } else {
                log::info!(
                    "No suitable wgpu adapter found out of the {} available ones: {}",
                    available_adapters.len(),
                    describe_adapters(available_adapters)
                );
            }
        })?;

    if 1 < available_adapters.len() {
        log::info!(
            "There are {} available wgpu adapters: {}",
            available_adapters.len(),
            describe_adapters(available_adapters)
        );
    }

    Ok(adapter)
}

impl RenderState {
    /// Creates a new [`RenderState`], containing everything needed for drawing egui with wgpu.
    ///
    /// # Errors
    /// Wgpu initialization may fail due to incompatible hardware or driver for a given config.
    pub async fn create(
        config: &WgpuConfiguration,
        instance: &wgpu::Instance,
        compatible_surface: Option<&wgpu::Surface<'static>>,
        options: RendererOptions,
    ) -> Result<Self, WgpuError> {
        profiling::scope!("RenderState::create"); // async yield give bad names using `profile_function`

        // This is always an empty list on web.
        #[cfg(not(target_arch = "wasm32"))]
        let available_adapters = {
            let backends = if let WgpuSetup::CreateNew(create_new) = &config.wgpu_setup {
                create_new.instance_descriptor.backends
            } else {
                wgpu::Backends::all()
            };

            instance.enumerate_adapters(backends).await
        };

        let (instance, adapter, device, queue) = match config.wgpu_setup.clone() {
            WgpuSetup::CreateNew(WgpuSetupCreateNew {
                instance_descriptor: _,
                display_handle: _,
                power_preference,
                native_adapter_selector: _native_adapter_selector,
                device_descriptor,
            }) => {
                let adapter = {
                    #[cfg(target_arch = "wasm32")]
                    {
                        request_adapter(instance, power_preference, compatible_surface, &[]).await
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(native_adapter_selector) = _native_adapter_selector {
                        native_adapter_selector(&available_adapters, compatible_surface)
                            .map_err(WgpuError::CustomNativeAdapterSelectionError)
                    } else {
                        request_adapter(
                            instance,
                            power_preference,
                            compatible_surface,
                            &available_adapters,
                        )
                        .await
                    }
                }?;

                let (device, queue) = {
                    profiling::scope!("request_device");
                    adapter
                        .request_device(&(*device_descriptor)(&adapter))
                        .await?
                };

                (instance.clone(), adapter, device, queue)
            }
            WgpuSetup::Existing(WgpuSetupExisting {
                instance,
                adapter,
                device,
                queue,
            }) => (instance, adapter, device, queue),
        };

        log_adapter_info(&adapter.get_info());

        let surface_formats = {
            profiling::scope!("get_capabilities");
            compatible_surface.map_or_else(
                || vec![wgpu::TextureFormat::Rgba8Unorm],
                |s| s.get_capabilities(&adapter).formats,
            )
        };
        // recon's fork: the application may choose the surface's format and colour space
        // (a 10-bit or an HDR surface); egui's own choice is the 8-bit one.
        let chosen = compatible_surface.and_then(|surface| {
            config
                .surface_format
                .as_ref()
                .and_then(|choose| choose(surface, &adapter))
        });
        let chosen = match chosen {
            Some(chosen) => chosen,
            None => SurfaceChoice {
                format: crate::preferred_framebuffer_format(&surface_formats)?,
                color_space: wgpu::SurfaceColorSpace::Auto,
                layer: None,
            },
        };
        // recon's fork: egui is drawn into a layer only when someone lays it onto the surface.
        #[cfg(feature = "winit")]
        let presenter_given = config.presenter.is_some();
        #[cfg(not(feature = "winit"))]
        let presenter_given = false;
        let layer = layer_drawn(chosen.layer, presenter_given);
        let surface_format = chosen.format;
        let target_format = layer.unwrap_or(surface_format);
        let target_color_space = chosen.color_space;

        let options = RendererOptions {
            dithering: dithers(options.dithering, target_format, layer.is_some()),
            ..options
        };
        let renderer = Renderer::new(&device, target_format, options);

        // On wasm, depending on feature flags, wgpu objects may or may not implement sync.
        // It doesn't make sense to switch to Rc for that special usecase, so simply disable the lint.
        #[allow(clippy::allow_attributes, clippy::arc_with_non_send_sync)] // For wasm
        Ok(Self {
            instance,
            adapter,
            #[cfg(not(target_arch = "wasm32"))]
            available_adapters,
            device,
            queue,
            target_format,
            surface_format,
            target_color_space,
            layered: layer.is_some(),
            renderer: Arc::new(RwLock::new(renderer)),
        })
    }
}

/// The layer egui is drawn into (recon's fork): the one `asked` of the surface's choice, when
/// a presenter is given to lay it onto the surface. Asked with none, it is an error, said
/// here (once: the render state is made once), and egui is drawn onto the surface itself.
fn layer_drawn(
    asked: Option<wgpu::TextureFormat>,
    presenter_given: bool,
) -> Option<wgpu::TextureFormat> {
    if asked.is_some() && !presenter_given {
        log::error!(
            "A layer was asked for the interface, and no presenter was given to lay it onto the surface: egui is drawn onto the surface"
        );
        return None;
    }
    asked
}

/// Whether egui's renderer dithers (recon's fork): as `asked`, except that egui's dither is a
/// step of an 8-bit target wide, which is noise of four steps on a 10-bit one and of no use
/// to a float one; and that in a layer it moves the colour and not the alpha, so it could
/// leave a premultiplied colour above its alpha.
fn dithers(asked: bool, target_format: wgpu::TextureFormat, layered: bool) -> bool {
    asked
        && !layered
        && !matches!(
            target_format,
            wgpu::TextureFormat::Rgb10a2Unorm | wgpu::TextureFormat::Rgba16Float
        )
}

fn describe_adapters(adapters: &[wgpu::Adapter]) -> String {
    if adapters.is_empty() {
        "(none)".to_owned()
    } else if adapters.len() == 1 {
        adapter_info_summary(&adapters[0].get_info())
    } else {
        adapters
            .iter()
            .map(|a| format!("{{{}}}", adapter_info_summary(&a.get_info())))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Specifies which action should be taken as consequence of a surface error.
pub enum SurfaceErrorAction {
    /// Do nothing and skip the current frame.
    SkipFrame,

    /// Reconfigure the existing surface, then skip the current frame.
    ///
    /// Calls [`wgpu::Surface::configure`] on the current surface object.
    /// Use for [`wgpu::CurrentSurfaceTexture::Outdated`].
    Reconfigure,

    /// Drop the surface, create a new one via [`wgpu::Instance::create_surface`], configure it,
    /// then skip the current frame.
    ///
    /// Use for [`wgpu::CurrentSurfaceTexture::Lost`], where reconfiguring the same surface
    /// object cannot recover.
    RecreateSurface,
}

/// Configuration for using wgpu with eframe or the egui-wgpu winit feature.
#[derive(Clone)]
pub struct WgpuConfiguration {
    /// Runtime-mutable configuration for the surface (present mode, frame latency).
    pub surface: SurfaceConfig,

    /// How to create the wgpu adapter & device
    pub wgpu_setup: WgpuSetup,

    /// Callback for surface status changes.
    ///
    /// Called with the [`wgpu::CurrentSurfaceTexture`] result whenever acquiring a frame
    /// does not return [`wgpu::CurrentSurfaceTexture::Success`]. For
    /// [`wgpu::CurrentSurfaceTexture::Suboptimal`], egui uses the frame as-is and
    /// defers surface reconfiguration to the next frame — the callback is not invoked
    /// in that case either.
    pub on_surface_status:
        Arc<dyn Fn(&wgpu::CurrentSurfaceTexture) -> SurfaceErrorAction + Send + Sync>,

    /// Chooses the format and the colour space of the window's surface (recon's fork).
    ///
    /// Called once, with the first window's surface and the adapter chosen, before the
    /// renderer is made. `None`, from the field or from the call, keeps egui's own choice:
    /// the first 8-bit format the surface offers, in wgpu's default colour space.
    ///
    /// What is returned must be one of the surface's
    /// [`wgpu::SurfaceCapabilities::format_capabilities`], or configuring the surface fails.
    /// egui writes its sRGB-encoded colours as they are to a format that is not `*Srgb`, so
    /// the interface is right only in a colour space that takes sRGB-encoded values, unless
    /// it is drawn into a layer ([`SurfaceChoice::layer`]).
    pub surface_format: Option<SurfaceFormatChooser>,

    /// Draws each frame of a surface whose choice asks for a layer (recon's fork).
    ///
    /// When [`SurfaceChoice::layer`] is given and so is this, egui is drawn into a layer of
    /// that format, the size of the window, cleared to transparent whatever the clear colour
    /// (so its colours are premultiplied by its alpha), with egui's dither off; then this is
    /// called once, in the same command encoder, to draw the surface from the layer. A layer
    /// asked with no presenter is an error, logged once, and egui is drawn onto the surface.
    ///
    /// A screenshot taken while layered (egui's `ViewportCommand::Screenshot`) is of the
    /// layer alone: what the presenter draws is not in it.
    #[cfg(feature = "winit")]
    pub presenter: Option<Presenter>,

    /// Given each window's surface and the adapter once a frame, before the frame is drawn
    /// (recon's fork), so that the application can read what the system says of the window's
    /// display while it is open ([`wgpu::Surface::display_hdr_info`]): the window may move to
    /// another monitor, and the system's HDR may be switched. It is called on every frame
    /// drawn, so it is the application's to keep it cheap: to decide quickly whether to ask
    /// the system, and how often.
    #[cfg(feature = "winit")]
    pub surface_watch: Option<SurfaceWatch>,
}

/// What [`WgpuConfiguration::surface_format`] chooses for the window's surface (recon's fork).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceChoice {
    /// The surface's format.
    pub format: wgpu::TextureFormat,

    /// The surface's colour space.
    pub color_space: wgpu::SurfaceColorSpace,

    /// The format of a layer egui is drawn into instead of the surface, for
    /// [`WgpuConfiguration::presenter`] to lay onto it; `None` draws egui onto the surface.
    /// It must be a format egui can render to with blending, such as
    /// [`wgpu::TextureFormat::Rgba8Unorm`].
    pub layer: Option<wgpu::TextureFormat>,
}

/// What [`WgpuConfiguration::surface_format`] holds: given the window's surface and the
/// adapter, what to configure the surface with, and whether egui is drawn into a layer.
pub type SurfaceFormatChooser =
    Arc<dyn Fn(&wgpu::Surface<'static>, &wgpu::Adapter) -> Option<SurfaceChoice> + Send + Sync>;

/// What [`WgpuConfiguration::presenter`] holds (recon's fork).
#[cfg(feature = "winit")]
pub type Presenter = Arc<dyn Fn(Present<'_>) + Send + Sync>;

/// What [`WgpuConfiguration::surface_watch`] holds (recon's fork): given the viewport whose
/// window is about to be drawn, its surface and the adapter.
#[cfg(feature = "winit")]
pub type SurfaceWatch =
    Arc<dyn Fn(egui::ViewportId, &wgpu::Surface<'static>, &wgpu::Adapter) + Send + Sync>;

/// What a [`Presenter`] is given to draw one frame of a surface from egui's layer (recon's
/// fork). egui's render pass has ended; the presenter begins its own on [`Self::surface`].
#[cfg(feature = "winit")]
pub struct Present<'a> {
    /// The device.
    pub device: &'a wgpu::Device,

    /// The queue the frame is submitted to.
    pub queue: &'a wgpu::Queue,

    /// The frame's command encoder, with egui's pass recorded in it.
    pub encoder: &'a mut wgpu::CommandEncoder,

    /// The layer egui was drawn into: [`RenderState::target_format`], premultiplied, the
    /// surface's size, made with `RENDER_ATTACHMENT | TEXTURE_BINDING`.
    pub layer: &'a wgpu::TextureView,

    /// The surface texture's view, to be drawn whole.
    pub surface: &'a wgpu::TextureView,

    /// The surface's format: [`RenderState::surface_format`].
    pub surface_format: wgpu::TextureFormat,

    /// The surface's colour space: [`RenderState::target_color_space`].
    pub color_space: wgpu::SurfaceColorSpace,

    /// The layer's and the surface's size in pixels.
    pub size_in_pixels: [u32; 2],

    /// The pixels a point the frame was drawn at.
    pub pixels_per_point: f32,

    /// The viewport whose window this is.
    pub viewport_id: egui::ViewportId,
}

// Compile-time check that `WgpuConfiguration` is `Send + Sync`.
// Deliberately not a `#[test]`: tests never run on wasm, but `cargo check` does.
// On wasm this only holds with `fragile-send-sync-non-atomic-wasm` and without threads;
// look at the feature flag for an explanation.
#[cfg(any(
    not(target_arch = "wasm32"),
    all(
        feature = "fragile-send-sync-non-atomic-wasm",
        not(target_feature = "atomics")
    ),
))]
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<WgpuConfiguration>();
};

impl core::fmt::Debug for WgpuConfiguration {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Self {
            surface,
            wgpu_setup,
            on_surface_status: _,
            surface_format: _,
            #[cfg(feature = "winit")]
                presenter: _,
            #[cfg(feature = "winit")]
                surface_watch: _,
        } = self;
        f.debug_struct("WgpuConfiguration")
            .field("surface", &surface)
            .field("wgpu_setup", &wgpu_setup)
            .finish_non_exhaustive()
    }
}

impl WgpuConfiguration {
    #[inline]
    pub fn with_surface_config(mut self, surface_config: SurfaceConfig) -> Self {
        self.surface = surface_config;
        self
    }
}

impl Default for WgpuConfiguration {
    fn default() -> Self {
        Self {
            surface: SurfaceConfig::HIGH_THROUGHPUT,

            // No display handle available at this point — callers should replace this with
            // `WgpuSetup::from_display_handle(...)` before creating the instance if one is available.
            wgpu_setup: WgpuSetup::without_display_handle(),
            on_surface_status: Arc::new(|status| match status {
                wgpu::CurrentSurfaceTexture::Outdated => {
                    // The compositor changed the surface (resize, scale, output, …). wgpu
                    // requires us to reconfigure before the next acquire. Skipping would mean
                    // we are stuck in `Outdated` forever.
                    log::trace!("Dropped frame with error: {status:?}");
                    SurfaceErrorAction::Reconfigure
                }
                wgpu::CurrentSurfaceTexture::Lost => {
                    // The underlying surface is gone and we need a fresh one from the `wgpu::Instance`.
                    log::debug!("Dropped frame with error: {status:?}");
                    SurfaceErrorAction::RecreateSurface
                }
                wgpu::CurrentSurfaceTexture::Occluded => {
                    // App is hidden (minimized / behind another window). Skip silently.
                    log::trace!("Skipping frame due to occlusion.");
                    SurfaceErrorAction::SkipFrame
                }
                _ => {
                    log::warn!("Dropped frame with error: {status:?}");
                    SurfaceErrorAction::SkipFrame
                }
            }),
            surface_format: None,
            #[cfg(feature = "winit")]
            presenter: None,
            #[cfg(feature = "winit")]
            surface_watch: None,
        }
    }
}

/// Find the framebuffer format that egui prefers
///
/// # Errors
/// Returns [`WgpuError::NoSurfaceFormatsAvailable`] if the given list of formats is empty.
pub fn preferred_framebuffer_format(
    formats: &[wgpu::TextureFormat],
) -> Result<wgpu::TextureFormat, WgpuError> {
    for &format in formats {
        if matches!(
            format,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
        ) {
            return Ok(format);
        }
    }

    formats
        .first()
        .copied()
        .ok_or(WgpuError::NoSurfaceFormatsAvailable)
}

/// Take's epi's depth/stencil bits and returns the corresponding wgpu format.
pub fn depth_format_from_bits(depth_buffer: u8, stencil_buffer: u8) -> Option<wgpu::TextureFormat> {
    match (depth_buffer, stencil_buffer) {
        (0, 8) => Some(wgpu::TextureFormat::Stencil8),
        (16, 0) => Some(wgpu::TextureFormat::Depth16Unorm),
        (24, 0) => Some(wgpu::TextureFormat::Depth24Plus),
        (24, 8) => Some(wgpu::TextureFormat::Depth24PlusStencil8),
        (32, 0) => Some(wgpu::TextureFormat::Depth32Float),
        (32, 8) => Some(wgpu::TextureFormat::Depth32FloatStencil8),
        _ => None,
    }
}

// ---------------------------------------------------------------------------

fn log_adapter_info(info: &wgpu::AdapterInfo) {
    let summary = adapter_info_summary(info);

    let is_test = cfg!(test); // Software rasterizers are expected (and preferred) during testing!

    if info.device_type == wgpu::DeviceType::Cpu && !is_test {
        log::warn!("Software rasterizer detected - loss of performance expected. {summary}");
    } else {
        log::debug!("wgpu adapter: {summary}");
    }
}

/// A human-readable summary about an adapter
pub fn adapter_info_summary(info: &wgpu::AdapterInfo) -> String {
    let wgpu::AdapterInfo {
        name,
        vendor,
        device,
        device_type,
        driver,
        driver_info,
        backend,
        device_pci_bus_id,
        subgroup_min_size,
        subgroup_max_size,
        transient_saves_memory,
        limit_bucket,
    } = &info;

    // Example values:
    // > name: "llvmpipe (LLVM 16.0.6, 256 bits)", device_type: Cpu, backend: Vulkan, driver: "llvmpipe", driver_info: "Mesa 23.1.6-arch1.4 (LLVM 16.0.6)"
    // > name: "Apple M1 Pro", device_type: IntegratedGpu, backend: Metal, driver: "", driver_info: ""
    // > name: "ANGLE (Apple, Apple M1 Pro, OpenGL 4.1)", device_type: IntegratedGpu, backend: Gl, driver: "", driver_info: ""

    use core::fmt::Write as _;

    let mut summary = format!("backend: {backend:?}, device_type: {device_type:?}");

    if !name.is_empty() {
        write!(summary, ", name: {name:?}").ok();
    }
    if !driver.is_empty() {
        write!(summary, ", driver: {driver:?}").ok();
    }
    if !driver_info.is_empty() {
        write!(summary, ", driver_info: {driver_info:?}").ok();
    }
    if *vendor != 0 {
        #[cfg(not(target_arch = "wasm32"))]
        {
            write!(
                summary,
                ", vendor: {} (0x{vendor:04X})",
                parse_vendor_id(*vendor)
            )
            .ok();
        }
        #[cfg(target_arch = "wasm32")]
        {
            write!(summary, ", vendor: 0x{vendor:04X}").ok();
        }
    }
    if *device != 0 {
        write!(summary, ", device: 0x{device:02X}").ok();
    }
    if !device_pci_bus_id.is_empty() {
        write!(summary, ", pci_bus_id: {device_pci_bus_id:?}").ok();
    }
    if *subgroup_min_size != 0 || *subgroup_max_size != 0 {
        write!(
            summary,
            ", subgroup_size: {subgroup_min_size}..={subgroup_max_size}"
        )
        .ok();
    }
    write!(
        summary,
        ", transient_saves_memory: {transient_saves_memory:?}"
    )
    .ok();
    write!(summary, ", limit_bucket: {limit_bucket:?}").ok();

    summary
}

/// Tries to parse the adapter's vendor ID to a human-readable string.
#[cfg(not(target_arch = "wasm32"))]
pub fn parse_vendor_id(vendor_id: u32) -> &'static str {
    match vendor_id {
        wgpu::hal::auxil::db::amd::VENDOR => "AMD",
        wgpu::hal::auxil::db::apple::VENDOR => "Apple",
        wgpu::hal::auxil::db::arm::VENDOR => "ARM",
        wgpu::hal::auxil::db::broadcom::VENDOR => "Broadcom",
        wgpu::hal::auxil::db::imgtec::VENDOR => "Imagination Technologies",
        wgpu::hal::auxil::db::intel::VENDOR => "Intel",
        wgpu::hal::auxil::db::mesa::VENDOR => "Mesa",
        wgpu::hal::auxil::db::nvidia::VENDOR => "NVIDIA",
        wgpu::hal::auxil::db::qualcomm::VENDOR => "Qualcomm",
        _ => "Unknown",
    }
}

// recon's fork: what decides whether egui is drawn into a layer, and whether it dithers.
#[cfg(test)]
mod tests {
    use super::{dithers, layer_drawn};
    use wgpu::TextureFormat;

    #[test]
    fn a_layer_is_drawn_only_when_asked_and_a_presenter_lays_it() {
        let layer = Some(TextureFormat::Rgba8Unorm);
        assert_eq!(layer_drawn(layer, true), layer);
        assert_eq!(layer_drawn(layer, false), None);
        assert_eq!(layer_drawn(None, true), None);
        assert_eq!(layer_drawn(None, false), None);
    }

    #[test]
    fn egui_dithers_only_an_8_bit_target_drawn_onto_the_surface() {
        assert!(dithers(true, TextureFormat::Bgra8Unorm, false));
        assert!(dithers(true, TextureFormat::Rgba8Unorm, false));
        assert!(!dithers(false, TextureFormat::Rgba8Unorm, false));
        assert!(!dithers(true, TextureFormat::Rgba8Unorm, true));
        assert!(!dithers(true, TextureFormat::Rgb10a2Unorm, false));
        assert!(!dithers(true, TextureFormat::Rgba16Float, false));
    }
}
