use crate::{Corners, Pixels};
use std::{any::Any, num::NonZeroU64};

/// Identifies a GPU texture that its owner registered with a window's
/// renderer, so that elements can paint it with
/// [`Window::paint_external_texture`](crate::Window::paint_external_texture).
///
/// Ids are minted by the renderer's [`ExternalTextureHost`] when a texture is
/// registered. `gpui` only carries them from the element to the renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExternalTextureId(NonZeroU64);

impl ExternalTextureId {
    /// Wraps a value minted by an [`ExternalTextureHost`] implementation.
    pub const fn new(value: NonZeroU64) -> Self {
        Self(value)
    }

    /// The value this id was created from.
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

/// The renderer object through which elements create and register textures
/// that they render themselves, such as a 3D viewport or a video frame, and
/// that the renderer then composites without copying them through the CPU.
///
/// Each GPU backend provides its own host type, which exposes the backend's
/// device and a way to register textures. `gpui` does not depend on any GPU
/// API, so callers reach that type by downcasting [`Self::as_any`].
///
/// Lifetime rules:
///
/// - Textures are registered and unregistered through the backend's host;
///   `gpui` only carries [`ExternalTextureId`]s.
/// - Painting an id that is no longer registered does not crash: the renderer
///   skips it and logs once at `debug` level.
/// - Textures are sampled as RGBA with premultiplied alpha.
///
/// # Example
///
/// ```
/// use gpui::{ExternalTextureHost, Window};
/// use std::any::Any;
///
/// /// Stands in for a backend's host, such as
/// /// `gpui_renderer_wgpu::WgpuTextureHost`.
/// struct BackendTextureHost {
///     generation: u64,
/// }
///
/// impl ExternalTextureHost for BackendTextureHost {
///     fn as_any(&self) -> &dyn Any {
///         self
///     }
///
///     fn device_generation(&self) -> u64 {
///         self.generation
///     }
/// }
///
/// /// Returns the generation of the window's GPU device, or `None` when the
/// /// window's renderer has no external texture support or is another backend.
/// fn backend_device_generation(window: &Window) -> Option<u64> {
///     let host = window.external_texture_host()?;
///     let backend = host.as_any().downcast_ref::<BackendTextureHost>()?;
///     Some(backend.generation)
/// }
/// ```
pub trait ExternalTextureHost: Send + Sync + 'static {
    /// The host as [`Any`], to downcast it to the backend's host type.
    fn as_any(&self) -> &dyn Any;

    /// Changes whenever the GPU device is recreated, for example after a
    /// device loss, so that owners know to rebuild their GPU resources and
    /// register them again.
    fn device_generation(&self) -> u64;
}

/// How an external texture is filtered when its size on screen differs from
/// its size in texels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureSampling {
    /// Interpolates between neighboring texels.
    #[default]
    Linear,
    /// Takes the nearest texel, keeping hard pixel edges.
    Nearest,
}

/// How [`Window::paint_external_texture`](crate::Window::paint_external_texture)
/// draws a texture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExternalTextureOptions {
    /// The radii of the corners the texture is clipped to.
    pub corner_radii: Corners<Pixels>,
    /// The texture's opacity, from `0.0` to `1.0`, multiplied by the opacity
    /// of the elements it is painted in.
    pub opacity: f32,
    /// How the texture is filtered when scaled.
    pub sampling: TextureSampling,
}

impl Default for ExternalTextureOptions {
    fn default() -> Self {
        Self {
            corner_radii: Corners::default(),
            opacity: 1.,
            sampling: TextureSampling::default(),
        }
    }
}
