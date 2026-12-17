use gpui::ExternalTextureId;
use gpui_util::collections::FxHashMap;
use parking_lot::Mutex;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

/// Formats the external texture pipeline can sample, when the adapter can filter them.
const CANDIDATE_FORMATS: [wgpu::TextureFormat; 5] = [
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba8UnormSrgb,
    wgpu::TextureFormat::Bgra8Unorm,
    wgpu::TextureFormat::Bgra8UnormSrgb,
    wgpu::TextureFormat::Rgba16Float,
];

/// Lets elements render into textures on the same device and queue as the
/// window's renderer, and register them so that
/// [`Window::paint_external_texture`](gpui::Window::paint_external_texture)
/// composites them without copies.
///
/// Reach it from a window by downcasting
/// [`Window::external_texture_host`](gpui::Window::external_texture_host).
/// Every window that shares a GPU device shares one host, so a registered
/// texture can be painted in any of them.
///
/// Work submitted to [`Self::queue`] before a frame is drawn shows in that
/// frame: the renderer submits to the same queue afterwards.
///
/// When the device is lost and recreated, windows hand out a new host with a
/// new [`device_generation`](gpui::ExternalTextureHost::device_generation).
/// Textures of the old host are no longer drawn, so owners must recreate them
/// on the new device and register them again.
pub struct WgpuTextureHost {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    adapter_info: wgpu::AdapterInfo,
    generation: u64,
    registry: Arc<Registry>,
}

impl WgpuTextureHost {
    pub(crate) fn new(
        adapter: &wgpu::Adapter,
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
    ) -> Self {
        static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);
        let supported_formats = CANDIDATE_FORMATS
            .into_iter()
            .filter(|format| {
                let features = adapter.get_texture_format_features(*format);
                features
                    .allowed_usages
                    .contains(wgpu::TextureUsages::TEXTURE_BINDING)
                    && features
                        .flags
                        .contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
            })
            .collect();
        Self {
            device,
            queue,
            adapter_info: adapter.get_info(),
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            registry: Arc::new(Registry {
                supported_formats,
                entries: Mutex::default(),
            }),
        }
    }

    /// Changes whenever the GPU device is recreated; see
    /// [`gpui::ExternalTextureHost::device_generation`].
    pub fn device_generation(&self) -> u64 {
        self.generation
    }

    /// The device that registered textures must be created on.
    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    /// The queue the renderer submits frames to.
    pub fn queue(&self) -> &Arc<wgpu::Queue> {
        &self.queue
    }

    pub fn adapter_info(&self) -> wgpu::AdapterInfo {
        self.adapter_info.clone()
    }

    /// The formats [`Self::register`] accepts.
    ///
    /// `Rgba8Unorm` and `Bgra8Unorm` hold sRGB-encoded colors, like the rest of
    /// GPUI, and are drawn as they are. The `Srgb` formats and `Rgba16Float`
    /// hold linear colors, which are encoded to sRGB when drawn. Colors are
    /// premultiplied by alpha in every format.
    pub fn supported_formats(&self) -> &[wgpu::TextureFormat] {
        &self.registry.supported_formats
    }

    /// Registers `texture` so that elements can paint it by the returned
    /// registration's id. Dropping the registration unregisters it.
    ///
    /// The texture must have been created on [`Self::device`].
    pub fn register(
        &self,
        texture: &wgpu::Texture,
    ) -> Result<ExternalTextureRegistration, UnsupportedExternalTexture> {
        // Process-wide, so that an id registered with a host of a lost device
        // never names a texture of the host that replaces it.
        static ID_COUNTER: AtomicU64 = AtomicU64::new(0);
        let entry = RegisteredTexture::new(texture, &self.registry.supported_formats, 0)?;
        let id = ExternalTextureId::new(
            NonZeroU64::MIN.saturating_add(ID_COUNTER.fetch_add(1, Ordering::Relaxed)),
        );
        self.registry.entries.lock().insert(id, entry);
        Ok(ExternalTextureRegistration {
            id,
            registry: Arc::downgrade(&self.registry),
        })
    }

    /// The texture registered under `id`, for the renderer to draw.
    pub(crate) fn registered_texture(&self, id: ExternalTextureId) -> Option<RegisteredTexture> {
        self.registry.entries.lock().get(&id).cloned()
    }
}

#[cfg(not(target_family = "wasm"))]
impl gpui::ExternalTextureHost for WgpuTextureHost {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn device_generation(&self) -> u64 {
        WgpuTextureHost::device_generation(self)
    }
}

struct Registry {
    supported_formats: Vec<wgpu::TextureFormat>,
    entries: Mutex<FxHashMap<ExternalTextureId, RegisteredTexture>>,
}

/// A texture registered with a [`WgpuTextureHost`]. Dropping it unregisters
/// the texture; a scene that still paints its id skips it.
pub struct ExternalTextureRegistration {
    id: ExternalTextureId,
    registry: Weak<Registry>,
}

impl ExternalTextureRegistration {
    /// The id to paint with
    /// [`Window::paint_external_texture`](gpui::Window::paint_external_texture).
    pub fn id(&self) -> ExternalTextureId {
        self.id
    }

    /// Draws `texture` under this registration's id from the next frame on,
    /// for example after a resize, without changing the id that elements
    /// paint. The texture must have been created on the host's device.
    ///
    /// Does nothing once the host is gone, since nothing can draw the id any
    /// more.
    pub fn replace(&self, texture: &wgpu::Texture) -> Result<(), UnsupportedExternalTexture> {
        let Some(registry) = self.registry.upgrade() else {
            return Ok(());
        };
        let mut entries = registry.entries.lock();
        let revision = entries
            .get(&self.id)
            .map_or(0, |entry| entry.revision.wrapping_add(1));
        let entry = RegisteredTexture::new(texture, &registry.supported_formats, revision)?;
        entries.insert(self.id, entry);
        Ok(())
    }
}

impl Drop for ExternalTextureRegistration {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            registry.entries.lock().remove(&self.id);
        }
    }
}

/// How the colors stored in a texture's format must be converted for GPUI's
/// shaders, which work in sRGB-encoded colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextureColorEncoding {
    /// Already sRGB-encoded; drawn as stored.
    Srgb,
    /// Linear; encoded to sRGB when drawn.
    Linear,
}

impl TextureColorEncoding {
    fn of(format: wgpu::TextureFormat) -> Self {
        if format.has_srgb_suffix() || format == wgpu::TextureFormat::Rgba16Float {
            Self::Linear
        } else {
            Self::Srgb
        }
    }
}

#[derive(Clone)]
pub(crate) struct RegisteredTexture {
    pub view: wgpu::TextureView,
    pub color_encoding: TextureColorEncoding,
    /// Changes each time the texture is replaced, so that cached bind groups
    /// of the previous texture are rebuilt.
    pub revision: u64,
}

impl RegisteredTexture {
    fn new(
        texture: &wgpu::Texture,
        supported_formats: &[wgpu::TextureFormat],
        revision: u64,
    ) -> Result<Self, UnsupportedExternalTexture> {
        let format = texture.format();
        if !supported_formats.contains(&format) {
            return Err(UnsupportedExternalTexture::Format(format));
        }
        if texture.dimension() != wgpu::TextureDimension::D2 {
            return Err(UnsupportedExternalTexture::Dimension(texture.dimension()));
        }
        if texture.depth_or_array_layers() != 1 {
            return Err(UnsupportedExternalTexture::Layers(
                texture.depth_or_array_layers(),
            ));
        }
        if texture.sample_count() != 1 {
            return Err(UnsupportedExternalTexture::Multisampled(
                texture.sample_count(),
            ));
        }
        if !texture
            .usage()
            .contains(wgpu::TextureUsages::TEXTURE_BINDING)
        {
            return Err(UnsupportedExternalTexture::NotSampleable);
        }
        Ok(Self {
            view: texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("external_texture_view"),
                ..Default::default()
            }),
            color_encoding: TextureColorEncoding::of(format),
            revision,
        })
    }
}

/// Why a texture cannot be registered with a [`WgpuTextureHost`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnsupportedExternalTexture {
    #[error("external textures cannot have format {0:?}; see WgpuTextureHost::supported_formats")]
    Format(wgpu::TextureFormat),
    #[error("external textures must be 2D, not {0:?}")]
    Dimension(wgpu::TextureDimension),
    #[error("external textures must have one layer, not {0}")]
    Layers(u32),
    #[error("external textures must have one sample per pixel, not {0}")]
    Multisampled(u32),
    #[error("external textures must have TEXTURE_BINDING usage")]
    NotSampleable,
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::WgpuContext;

    fn host() -> anyhow::Result<WgpuTextureHost> {
        let (context, _) = WgpuContext::new_headless()?;
        Ok(WgpuTextureHost::new(
            &context.adapter,
            Arc::clone(&context.device),
            Arc::clone(&context.queue),
        ))
    }

    fn texture(
        host: &WgpuTextureHost,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        host.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("external_texture_host_test"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    fn sampled(host: &WgpuTextureHost, format: wgpu::TextureFormat) -> wgpu::Texture {
        texture(host, format, wgpu::TextureUsages::TEXTURE_BINDING)
    }

    #[test]
    fn registered_texture_is_drawable_until_its_registration_drops() -> anyhow::Result<()> {
        let host = host()?;
        let registration = host.register(&sampled(&host, wgpu::TextureFormat::Rgba8Unorm))?;
        let id = registration.id();
        assert!(host.registered_texture(id).is_some());

        drop(registration);
        assert!(host.registered_texture(id).is_none());
        Ok(())
    }

    #[test]
    fn replacing_keeps_the_id_and_changes_the_revision() -> anyhow::Result<()> {
        let host = host()?;
        let first = sampled(&host, wgpu::TextureFormat::Rgba8Unorm);
        let registration = host.register(&first)?;
        let before = host
            .registered_texture(registration.id())
            .map(|texture| texture.revision);

        registration.replace(&sampled(&host, wgpu::TextureFormat::Rgba16Float))?;

        let after = host
            .registered_texture(registration.id())
            .ok_or_else(|| anyhow::anyhow!("replaced texture is no longer registered"))?;
        assert_ne!(Some(after.revision), before);
        assert_eq!(after.color_encoding, TextureColorEncoding::Linear);
        assert_ne!(after.view.texture(), &first);
        Ok(())
    }

    #[test]
    fn colors_are_linear_in_srgb_and_float_formats_only() -> anyhow::Result<()> {
        let host = host()?;
        for (format, expected) in [
            (wgpu::TextureFormat::Rgba8Unorm, TextureColorEncoding::Srgb),
            (wgpu::TextureFormat::Bgra8Unorm, TextureColorEncoding::Srgb),
            (
                wgpu::TextureFormat::Rgba8UnormSrgb,
                TextureColorEncoding::Linear,
            ),
            (
                wgpu::TextureFormat::Bgra8UnormSrgb,
                TextureColorEncoding::Linear,
            ),
            (
                wgpu::TextureFormat::Rgba16Float,
                TextureColorEncoding::Linear,
            ),
        ] {
            assert!(host.supported_formats().contains(&format), "{format:?}");
            let registration = host.register(&sampled(&host, format))?;
            let registered = host.registered_texture(registration.id());
            assert_eq!(
                registered.map(|texture| texture.color_encoding),
                Some(expected),
                "{format:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn textures_the_pipeline_cannot_sample_are_rejected() -> anyhow::Result<()> {
        let host = host()?;
        assert_eq!(
            host.register(&sampled(&host, wgpu::TextureFormat::R8Unorm))
                .err(),
            Some(UnsupportedExternalTexture::Format(
                wgpu::TextureFormat::R8Unorm
            ))
        );
        let render_only = texture(
            &host,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        assert_eq!(
            host.register(&render_only).err(),
            Some(UnsupportedExternalTexture::NotSampleable)
        );

        let registration = host.register(&sampled(&host, wgpu::TextureFormat::Rgba8Unorm))?;
        let revision = host
            .registered_texture(registration.id())
            .map(|texture| texture.revision);
        assert_eq!(
            registration.replace(&render_only),
            Err(UnsupportedExternalTexture::NotSampleable)
        );
        assert_eq!(
            host.registered_texture(registration.id())
                .map(|texture| texture.revision),
            revision,
            "a rejected replacement leaves the registered texture in place"
        );
        Ok(())
    }

    #[test]
    fn a_new_device_gets_a_new_generation_and_never_reuses_ids() -> anyhow::Result<()> {
        let lost = host()?;
        let lost_registration = lost.register(&sampled(&lost, wgpu::TextureFormat::Rgba8Unorm))?;
        let recovered = host()?;
        let recovered_registration =
            recovered.register(&sampled(&recovered, wgpu::TextureFormat::Rgba8Unorm))?;

        assert!(recovered.device_generation() > lost.device_generation());
        let as_trait: &dyn gpui::ExternalTextureHost = &recovered;
        assert_eq!(as_trait.device_generation(), recovered.device_generation());
        assert!(
            as_trait
                .as_any()
                .downcast_ref::<WgpuTextureHost>()
                .is_some()
        );
        assert_ne!(lost_registration.id(), recovered_registration.id());
        assert!(
            recovered
                .registered_texture(lost_registration.id())
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn registrations_outliving_their_host_do_nothing() -> anyhow::Result<()> {
        let host = host()?;
        let texture = sampled(&host, wgpu::TextureFormat::Rgba8Unorm);
        let registration = host.register(&texture)?;
        drop(host);

        assert_eq!(registration.replace(&texture), Ok(()));
        drop(registration);
        Ok(())
    }
}
