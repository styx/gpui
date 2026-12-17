use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, Corners, ExternalTextureId, ExternalTextureOptions, IntoElement,
    ParentElement as _, Pixels, Rgba, Styled as _, Window, div, fill, point, px, rgb, size,
};

use crate::cells::{Grid, label, painted, scene_root};
use crate::scene::{SceneSpec, element_view};

/// The color the texture is filled with, as sRGB bytes. `Rgba8Unorm` textures hold
/// sRGB-encoded colors, so a texel of these bytes is the same color as `rgb(0xf97316)`.
const TEXEL: [u8; 4] = [0xf9, 0x73, 0x16, 0xff];
const TEXEL_COLOR: u32 = 0xf97316;
/// The quad drawn after the texture in the "under a quad" cell.
const COVER_COLOR: u32 = 0x2563eb;

/// What the top row of [`external_textures`] paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TopRow {
    /// An external texture, as the catalog shows it.
    Textures,
    /// The quads of the bottom row, which the textures must look like.
    Quads,
}

/// Shows an external texture under each of the effects the window applies to it, above a quad
/// of the texture's color under the same effect.
pub(crate) fn external_textures() -> SceneSpec {
    scene(
        "external_textures",
        "The top row paints a texture filled with orange, which the window's renderer \
         composites; the bottom row paints orange quads. Each top cell looks exactly like the \
         cell below it: a full rectangle; one cut off by a clip on its right; one with corner \
         radii of 12, 3, 8 and 0 clockwise from the top left; a half-transparent one twice, by \
         its own opacity and by its element's, showing the checkerboard through it; and one \
         with a blue quad painted later covering its bottom half. On platforms whose renderer \
         can't composite external textures, the top row says so instead.",
        TopRow::Textures,
    )
}

/// [`external_textures`] with both rows painted as quads. Its images must match the catalog
/// scene's wherever external textures are supported.
pub(crate) fn external_textures_drawn_as_quads() -> SceneSpec {
    scene(
        "external_textures_drawn_as_quads",
        "external_textures with quads in place of its textures.",
        TopRow::Quads,
    )
}

fn scene(name: &'static str, description: &'static str, top_row: TopRow) -> SceneSpec {
    SceneSpec::new(
        name,
        description,
        size(px(720.), px(220.)),
        move |palette, window, cx| {
            let palette = *palette;
            let texture = match top_row {
                TopRow::Textures => Some(texture::solid(TEXEL, window).map(Rc::new)),
                TopRow::Quads => None,
            };
            element_view(cx, move |_, _| {
                let top: Vec<_> = Effect::ALL
                    .iter()
                    .map(|effect| match &texture {
                        None => sample(*effect, Fill::Quad),
                        Some(Some(texture)) => sample(*effect, Fill::Texture(texture.clone())),
                        Some(None) => label(&palette, "unsupported").into_any_element(),
                    })
                    .collect();
                let bottom = Effect::ALL.iter().map(|effect| sample(*effect, Fill::Quad));
                scene_root(&palette, "external textures · top: texture / bottom: quad").child(
                    Grid::new(
                        &palette,
                        size(px(88.), px(64.)),
                        Effect::ALL.map(Effect::name),
                    )
                    .row("external texture", top)
                    .row("quad", bottom),
                )
            })
        },
    )
}

#[derive(Clone, Copy, Debug)]
enum Effect {
    Plain,
    Clipped,
    Rounded,
    Opacity,
    ElementOpacity,
    UnderAQuad,
}

impl Effect {
    const ALL: [Effect; 6] = [
        Effect::Plain,
        Effect::Clipped,
        Effect::Rounded,
        Effect::Opacity,
        Effect::ElementOpacity,
        Effect::UnderAQuad,
    ];

    fn name(self) -> &'static str {
        match self {
            Effect::Plain => "plain",
            Effect::Clipped => "clipped",
            Effect::Rounded => "corner radii",
            Effect::Opacity => "opacity 0.5",
            Effect::ElementOpacity => "element opacity",
            Effect::UnderAQuad => "under a quad",
        }
    }

    fn corner_radii(self) -> Corners<Pixels> {
        match self {
            Effect::Rounded => Corners {
                top_left: px(12.),
                top_right: px(3.),
                bottom_right: px(8.),
                bottom_left: px(0.),
            },
            Effect::Plain
            | Effect::Clipped
            | Effect::Opacity
            | Effect::ElementOpacity
            | Effect::UnderAQuad => Corners::default(),
        }
    }

    fn opacity(self) -> f32 {
        match self {
            Effect::Opacity => 0.5,
            Effect::Plain
            | Effect::Clipped
            | Effect::Rounded
            | Effect::ElementOpacity
            | Effect::UnderAQuad => 1.,
        }
    }
}

/// How a cell paints its orange rectangle.
#[derive(Clone)]
enum Fill {
    Texture(Rc<texture::SolidTexture>),
    Quad,
}

/// A 64 × 40 rectangle filled as `fill` says, under `effect`.
fn sample(effect: Effect, fill_with: Fill) -> gpui::AnyElement {
    let canvas = painted(move |bounds, window, _: &mut App| match effect {
        Effect::Clipped => {
            let clip = Bounds::new(
                bounds.origin,
                size(bounds.size.width * 0.625, bounds.size.height),
            );
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                paint_fill(&fill_with, effect, bounds, window)
            });
        }
        Effect::UnderAQuad => {
            paint_fill(&fill_with, effect, bounds, window);
            let half = bounds.size.height * 0.5;
            window.paint_quad(fill(
                Bounds::new(
                    bounds.origin + point(px(0.), half),
                    size(bounds.size.width, half),
                ),
                rgb(COVER_COLOR),
            ));
        }
        Effect::Plain | Effect::Rounded | Effect::Opacity | Effect::ElementOpacity => {
            paint_fill(&fill_with, effect, bounds, window)
        }
    });
    let element = div().w(px(64.)).h(px(40.)).child(canvas);
    match effect {
        Effect::ElementOpacity => element.opacity(0.5).into_any_element(),
        Effect::Plain
        | Effect::Clipped
        | Effect::Rounded
        | Effect::Opacity
        | Effect::UnderAQuad => element.into_any_element(),
    }
}

fn paint_fill(fill_with: &Fill, effect: Effect, bounds: Bounds<Pixels>, window: &mut Window) {
    let corner_radii = effect.corner_radii();
    let opacity = effect.opacity();
    match fill_with {
        Fill::Texture(texture) => window.paint_external_texture(
            bounds,
            texture.id(),
            ExternalTextureOptions {
                corner_radii,
                opacity,
                ..ExternalTextureOptions::default()
            },
        ),
        Fill::Quad => {
            let color = Rgba {
                a: opacity,
                ..rgb(TEXEL_COLOR)
            };
            window.paint_quad(fill(bounds, color).corner_radii(corner_radii));
        }
    }
}

/// A solid-colored texture registered with the window's external texture host, on platforms
/// whose renderer has one.
mod texture {
    use super::*;

    cfg_select! {
        any(target_os = "linux", target_os = "freebsd") => {
            use gpui_renderer_wgpu::{ExternalTextureRegistration, WgpuTextureHost, wgpu};

            /// A texture that stays registered, and so paintable, while this is alive.
            pub(super) struct SolidTexture {
                registration: ExternalTextureRegistration,
            }

            impl SolidTexture {
                pub(super) fn id(&self) -> ExternalTextureId {
                    self.registration.id()
                }
            }

            /// A 4 × 4 `Rgba8Unorm` texture of `texel`, or `None` when the window's renderer
            /// can't composite external textures.
            pub(super) fn solid(texel: [u8; 4], window: &Window) -> Option<SolidTexture> {
                let host = window.external_texture_host()?;
                let host = host.as_any().downcast_ref::<WgpuTextureHost>()?;
                let extent = wgpu::Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                };
                let texture = host.device().create_texture(&wgpu::TextureDescriptor {
                    label: Some("external_textures_scene"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                host.queue().write_texture(
                    texture.as_image_copy(),
                    &texel.repeat(16),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * 4),
                        rows_per_image: Some(4),
                    },
                    extent,
                );
                let registration = host
                    .register(&texture)
                    .expect("an Rgba8Unorm texture with TEXTURE_BINDING is supported");
                Some(SolidTexture { registration })
            }
        }
        _ => {
            /// Never built: no renderer on this platform composites external textures.
            pub(super) enum SolidTexture {}

            impl SolidTexture {
                pub(super) fn id(&self) -> ExternalTextureId {
                    match *self {}
                }
            }

            pub(super) fn solid(_texel: [u8; 4], _window: &Window) -> Option<SolidTexture> {
                None
            }
        }
    }
}
