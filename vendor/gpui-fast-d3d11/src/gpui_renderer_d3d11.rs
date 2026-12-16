// Changed by the Tasklumen project; see vendor/README.md.
// Modified by Longbridge for gpui-fast.
#![cfg(target_os = "windows")]

mod directx_atlas;
mod directx_devices;
mod directx_renderer;
pub mod fast;
mod software_first;
mod switches;
#[cfg(any(test, feature = "headless-renderer"))]
mod headless;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use anyhow::{Context, Result};
use windows::Win32::Foundation::HWND;

use directx_devices::{DirectXDevices, try_to_recover_from_device_lost};
use software_first::SoftwareFirst;
pub use software_first::{Rendering, rendering, set_software_only};
pub use directx_renderer::D3D11Renderer;
#[cfg(any(test, feature = "headless-renderer"))]
pub use headless::D3D11HeadlessRenderer;

/// Text rendering preferences used by the D3D11 glyph shaders.
#[derive(Clone, Copy)]
pub struct FontRenderingParams {
    pub gamma_ratios: [f32; 4],
    pub grayscale_enhanced_contrast: f32,
    pub subpixel_enhanced_contrast: f32,
    pub is_bgr: bool,
}

/// Shared D3D11 devices for windows in one graphics session.
#[derive(Clone)]
pub struct D3D11Session {
    pub(crate) devices: DirectXDevices,
    disable_direct_composition: bool,
    invalidate_devices: Arc<AtomicBool>,
    software_first: SoftwareFirst,
    /// Set on the snapshot that replaces software devices by hardware ones.
    is_upgrade: bool,
}

impl D3D11Session {
    /// Creates the device set shared by the windows of a platform instance.
    pub fn new(disable_direct_composition: bool) -> Result<Self> {
        let (devices, software_first) =
            SoftwareFirst::start().context("Creating DirectX devices")?;
        Ok(Self {
            devices,
            disable_direct_composition,
            invalidate_devices: Arc::new(AtomicBool::new(false)),
            software_first,
            is_upgrade: false,
        })
    }

    /// Sets what wakes the frame thread once hardware devices can replace the software ones.
    pub fn on_hardware_ready(&self, wake: Box<dyn Fn() + Send>) {
        self.software_first.on_ready(wake);
    }

    /// Whether this snapshot replaces software devices that still work.
    pub fn is_upgrade(&self) -> bool {
        self.is_upgrade
    }

    /// Whether windows need a DirectComposition presentation target.
    pub fn uses_direct_composition(&self) -> bool {
        !self.disable_direct_composition
    }

    /// Creates the renderer for a window with the platform's font preferences.
    pub fn create_renderer(
        &self,
        hwnd: HWND,
        font_params: FontRenderingParams,
    ) -> Result<D3D11Renderer> {
        D3D11Renderer::new(
            hwnd,
            &self.devices,
            self.disable_direct_composition,
            font_params,
            self.invalidate_devices.clone(),
            self.software_first.clone(),
        )
        .context("Creating DirectX renderer")
    }

    /// Rebuilds one window's resources using the recovered session's devices.
    pub fn recover_renderer(&self, renderer: &mut D3D11Renderer) -> Result<()> {
        renderer.handle_device_lost(&self.devices)
    }

    /// True for snapshots of the same session, including after device replacement.
    pub fn same_session(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.invalidate_devices, &other.invalidate_devices)
    }

    /// Returns a check for the frame thread. On device loss the callback receives
    /// the replacement session snapshot to install before drawing again.
    pub fn device_monitor(
        &self,
        on_recovered: impl Fn(&D3D11Session) + Send + 'static,
    ) -> impl FnMut() -> Result<()> + Send + 'static {
        let mut graphics = self.clone();
        move || {
            if let Some(devices) = graphics.software_first.take_ready() {
                graphics.devices = devices;
                graphics.is_upgrade = true;
                on_recovered(&graphics);
                graphics.is_upgrade = false;
                return Ok(());
            }
            let device_lost = unsafe { graphics.devices.device.GetDeviceRemovedReason() };
            if let Err(error) = device_lost {
                log::error!("DirectX device lost detected: {error:?}");
                fast::on_device_removed(error.code().0);
            } else if !graphics.invalidate_devices.swap(false, Ordering::Acquire)
                && !switches::pretend_lost()
            {
                return Ok(());
            }
            switches::trace("device-lost");

            // Recreating the device too soon after loss can leave windows blank.
            std::thread::sleep(Duration::from_millis(350));
            let software = if switches::driver_first() {
                None
            } else {
                let devices = graphics.software_first.replace_lost();
                devices.inspect_err(|error| log::error!("no software devices: {error:#}")).ok()
            };
            graphics.devices = match software {
                Some(devices) => devices,
                None => try_to_recover_from_device_lost(|| {
                    DirectXDevices::new()
                        .context("Failed to recreate new DirectX devices after device lost")
                })?,
            };
            log::info!("DirectX devices successfully recreated.");

            // What was reported until now concerns the lost devices. Left standing, it would
            // replace the new ones too and count the same loss twice.
            graphics.invalidate_devices.store(false, Ordering::Release);
            on_recovered(&graphics);
            Ok(())
        }
    }
}
