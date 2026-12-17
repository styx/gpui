//! Shows a 3D scene that the application renders with wgpu, composited by GPUI like any
//! other element: it scrolls and clips with its list, takes rounded corners, and a tooltip
//! and a popover draw over it.
//!
//! The cube is rendered into a texture on GPUI's own device and queue, which
//! `gpui_renderer_wgpu::WgpuTextureHost` hands out on Linux. The example:
//!
//! - registers the texture once and `replace`s it when the viewport's size changes,
//! - renders in the viewport's paint phase, on `host.queue()`, so the frame GPUI is
//!   painting shows the new image,
//! - asks for another frame with `window.request_animation_frame()` only while the cube
//!   spins,
//! - rebuilds its GPU resources when `device_generation()` says the device was recreated,
//! - shows a placeholder where the window has no external texture host (macOS, Windows,
//!   the web), or where the host can't render the texture format it needs.
//!
//! Things to try:
//! - Hover the viewport for its tooltip, and open the popover over it.
//! - Scroll the list: the viewport clips against the list's edges.
//! - Turn on "Resize every frame", or start with `--resize-every-frame`: the viewport's
//!   texture is replaced every frame. GPU errors are logged; debug builds validate.

#![cfg_attr(target_family = "wasm", no_main)]

#[path = "example_support/fonts.rs"]
mod example_support;

use std::{cell::RefCell, f32::consts::TAU, rc::Rc};

use web_time::Instant;

use gpui::{
    Anchor, AnyView, App, Bounds, Context, Corners, Div, ExternalTextureOptions, Hsla,
    SharedString, Stateful, Window, WindowBounds, WindowOptions, anchored, canvas, deferred, div,
    prelude::*, px, rgb, size,
};
use gpui_platform::application;

/// The list's rows before and after the viewport, so that there is something to scroll.
const ROWS_AROUND_VIEWPORT: usize = 12;
const VIEWPORT_HEIGHT: f32 = 320.;
/// How far the viewport's height swings when it resizes every frame.
const RESIZE_AMPLITUDE: f32 = 80.;
/// Radians per second.
const SPIN_SPEED: f32 = 0.9;

struct ExternalTextureExample {
    viewport: Rc<RefCell<viewport::CubeViewport>>,
    spin: Spin,
    resize_every_frame: bool,
    popover_open: bool,
    started: Instant,
}

/// The cube's rotation: running from when it was started, or stopped at an angle.
enum Spin {
    Running { since: Instant, from: f32 },
    Stopped { at: f32 },
}

impl Spin {
    fn angle(&self, now: Instant) -> f32 {
        match *self {
            Spin::Running { since, from } => {
                (from + (now - since).as_secs_f32() * SPIN_SPEED) % TAU
            }
            Spin::Stopped { at } => at,
        }
    }

    fn toggled(&self, now: Instant) -> Spin {
        match self {
            Spin::Running { .. } => Spin::Stopped {
                at: self.angle(now),
            },
            Spin::Stopped { at } => Spin::Running {
                since: now,
                from: *at,
            },
        }
    }

    fn is_running(&self) -> bool {
        matches!(self, Spin::Running { .. })
    }
}

impl ExternalTextureExample {
    fn new(resize_every_frame: bool) -> Self {
        let now = Instant::now();
        Self {
            viewport: Rc::new(RefCell::new(viewport::CubeViewport::default())),
            spin: Spin::Running {
                since: now,
                from: 0.,
            },
            resize_every_frame,
            popover_open: true,
            started: now,
        }
    }

    fn viewport_height(&self, now: Instant) -> f32 {
        if self.resize_every_frame {
            let phase = (now - self.started).as_secs_f32() * 2.;
            VIEWPORT_HEIGHT + RESIZE_AMPLITUDE * phase.sin()
        } else {
            VIEWPORT_HEIGHT
        }
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let spin_label = if self.spin.is_running() {
            "Stop spinning"
        } else {
            "Spin"
        };
        let resize_label = if self.resize_every_frame {
            "Stop resizing"
        } else {
            "Resize every frame"
        };
        div()
            .flex()
            .gap_2()
            .child(
                button("spin", spin_label).on_click(cx.listener(|this, _, _, cx| {
                    this.spin = this.spin.toggled(Instant::now());
                    cx.notify();
                })),
            )
            .child(
                button("resize", resize_label).on_click(cx.listener(|this, _, _, cx| {
                    this.resize_every_frame = !this.resize_every_frame;
                    cx.notify();
                })),
            )
    }

    /// A button in the viewport's corner, as a 3D viewport's view menu would be, whose
    /// popover drops down over the rendered scene.
    fn render_popover_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        button("popover", "View ▾")
            .on_click(cx.listener(|this, _, _, cx| {
                this.popover_open = !this.popover_open;
                cx.notify();
            }))
            .when(self.popover_open, |this| {
                this.child(
                    deferred(
                        anchored().anchor(Anchor::TopLeft).child(
                            popover()
                                .mt_8()
                                .w(px(260.))
                                .child("A popover over the viewport.")
                                .child(
                                    "GPUI draws it after the external texture, so it \
                                     stays on top.",
                                ),
                        ),
                    )
                    .priority(1),
                )
            })
    }

    fn render_viewport(&self, now: Instant, cx: &mut Context<Self>) -> impl IntoElement {
        let angle = self.spin.angle(now);
        let viewport = self.viewport.clone();
        let content = match self.viewport.borrow().unavailable() {
            Some(reason) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0xd1d5db))
                .child(reason)
                .into_any_element(),
            None => canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let texture = viewport.borrow_mut().paint(angle, bounds, window);
                    if let Some(texture) = texture {
                        window.paint_external_texture(
                            bounds,
                            texture,
                            ExternalTextureOptions {
                                corner_radii: Corners::all(px(12.)),
                                ..ExternalTextureOptions::default()
                            },
                        );
                    }
                },
            )
            .size_full()
            .into_any_element(),
        };
        div()
            .id("viewport")
            .relative()
            .w_full()
            .h(px(self.viewport_height(now)))
            .rounded(px(12.))
            .bg(rgb(0x1f2937))
            .tooltip(tooltip(
                "Rendered with wgpu on GPUI's device and composited without a copy",
            ))
            .child(content)
            .child(
                div()
                    .absolute()
                    .top_3()
                    .left_3()
                    .child(self.render_popover_button(cx)),
            )
    }
}

impl Render for ExternalTextureExample {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let animating = self.spin.is_running() || self.resize_every_frame;
        if animating && self.viewport.borrow().unavailable().is_none() {
            window.request_animation_frame();
        }
        let rows = |range: std::ops::Range<usize>| range.map(|index| list_row(index));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf9fafb))
            .text_color(rgb(0x111827))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .border_b_1()
                    .border_color(rgb(0xe5e7eb))
                    .child(self.render_controls(cx))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x6b7280))
                            .child(self.viewport.borrow().description()),
                    ),
            )
            .child(
                div()
                    .id("list")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(rows(0..ROWS_AROUND_VIEWPORT / 2))
                    .child(self.render_viewport(now, cx))
                    .children(rows(ROWS_AROUND_VIEWPORT / 2..ROWS_AROUND_VIEWPORT)),
            )
    }
}

fn list_row(index: usize) -> Div {
    div()
        .p_3()
        .rounded_md()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xe5e7eb))
        .child(format!("Row {}", index + 1))
}

fn button(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .bg(rgb(0x111827))
        .text_color(rgb(0xffffff))
        .cursor_pointer()
        .child(label)
}

fn popover() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_md()
        .shadow_lg()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(Hsla::black().opacity(0.1))
        .text_color(rgb(0x111827))
        .text_sm()
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(0x111827))
            .text_color(rgb(0xffffff))
            .text_sm()
            .child(self.0.clone())
    }
}

fn tooltip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tooltip(text.into())).into()
}

/// The cube's viewport: renders with wgpu where the window hands out a
/// `gpui_renderer_wgpu::WgpuTextureHost`, and explains why not elsewhere.
mod viewport {
    use super::*;

    cfg_select! {
        any(target_os = "linux", target_os = "freebsd") => {
            pub(super) use wgpu_viewport::CubeViewport;
        }
        _ => {
            /// Other platforms' renderers don't composite external textures yet.
            #[derive(Default)]
            pub(super) struct CubeViewport;

            impl CubeViewport {
                pub(super) fn paint(
                    &mut self,
                    _angle: f32,
                    _bounds: Bounds<gpui::Pixels>,
                    _window: &mut Window,
                ) -> Option<gpui::ExternalTextureId> {
                    None
                }

                pub(super) fn unavailable(&self) -> Option<SharedString> {
                    Some("This platform's renderer can't composite external textures yet.".into())
                }

                pub(super) fn description(&self) -> SharedString {
                    "No external texture host on this platform.".into()
                }
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    mod wgpu_viewport {
        use super::*;
        use gpui::{ExternalTextureId, Pixels};
        use gpui_renderer_wgpu::{
            ExternalTextureRegistration, UnsupportedExternalTexture, WgpuTextureHost, wgpu,
        };

        /// The format the cube is resolved into. An sRGB format, so the shader writes linear
        /// colors and GPUI encodes them when it composites the texture.
        const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
        const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
        /// Every adapter supports 4× multisampling of these formats.
        const SAMPLE_COUNT: u32 = 4;

        #[derive(Default)]
        pub(in super::super) struct CubeViewport {
            state: State,
        }

        #[derive(Default)]
        enum State {
            /// Not painted yet.
            #[default]
            Unknown,
            /// The window can't composite the cube, for this reason.
            Unavailable(SharedString),
            Ready(Box<Renderer>),
        }

        impl CubeViewport {
            /// Renders the cube at `angle` into a texture the size of `bounds` in device
            /// pixels, and returns the texture's id for the window to paint.
            pub(in super::super) fn paint(
                &mut self,
                angle: f32,
                bounds: Bounds<Pixels>,
                window: &mut Window,
            ) -> Option<ExternalTextureId> {
                let host = window.external_texture_host();
                let Some(host) = host
                    .as_ref()
                    .and_then(|host| host.as_any().downcast_ref::<WgpuTextureHost>())
                else {
                    self.state = State::Unavailable(
                        "This window's renderer can't composite external textures.".into(),
                    );
                    return None;
                };
                let current = matches!(
                    &self.state,
                    State::Ready(renderer) if renderer.device_generation == host.device_generation()
                );
                if !current {
                    // A new device: everything made on the old one is useless now.
                    self.state = match Renderer::new(host) {
                        Ok(renderer) => State::Ready(Box::new(renderer)),
                        Err(reason) => State::Unavailable(reason),
                    };
                }
                let State::Ready(renderer) = &mut self.state else {
                    return None;
                };
                let scale_factor = window.scale_factor();
                let device_size = (
                    (f32::from(bounds.size.width) * scale_factor).round() as u32,
                    (f32::from(bounds.size.height) * scale_factor).round() as u32,
                );
                match renderer.render(host, angle, device_size) {
                    Ok(texture) => Some(texture),
                    Err(error) => {
                        self.state = State::Unavailable(error.to_string().into());
                        None
                    }
                }
            }

            pub(in super::super) fn unavailable(&self) -> Option<SharedString> {
                match &self.state {
                    State::Unavailable(reason) => Some(reason.clone()),
                    State::Unknown | State::Ready(_) => None,
                }
            }

            pub(in super::super) fn description(&self) -> SharedString {
                match &self.state {
                    State::Unknown => "Starting…".into(),
                    State::Unavailable(reason) => reason.clone(),
                    State::Ready(renderer) => renderer.description.clone(),
                }
            }
        }

        struct Renderer {
            device: wgpu::Device,
            queue: wgpu::Queue,
            device_generation: u64,
            description: SharedString,
            pipeline: wgpu::RenderPipeline,
            uniforms: wgpu::Buffer,
            bind_group: wgpu::BindGroup,
            /// `None` until the first paint, which knows the viewport's size.
            targets: Option<Targets>,
        }

        /// What the cube is drawn into, at one size.
        struct Targets {
            size: (u32, u32),
            multisampled: wgpu::TextureView,
            depth: wgpu::TextureView,
            resolved_view: wgpu::TextureView,
            registration: ExternalTextureRegistration,
        }

        impl Renderer {
            fn new(host: &WgpuTextureHost) -> Result<Self, SharedString> {
                if !host.supported_formats().contains(&COLOR_FORMAT) {
                    return Err(format!("The renderer can't composite {COLOR_FORMAT:?}.").into());
                }
                let device = (**host.device()).clone();
                let queue = (**host.queue()).clone();
                let adapter = host.adapter_info();
                let description = format!(
                    "Rendered on {} ({:?}, {}), device generation {}.",
                    adapter.name,
                    adapter.backend,
                    adapter.driver_info,
                    host.device_generation()
                )
                .into();

                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("cube"),
                    source: wgpu::ShaderSource::Wgsl(CUBE_SHADER.into()),
                });
                let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("cube_uniforms"),
                    size: UNIFORM_SIZE,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind_group_layout =
                    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                        label: Some("cube_bind_group_layout"),
                        entries: &[wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::VERTEX,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: wgpu::BufferSize::new(UNIFORM_SIZE),
                            },
                            count: None,
                        }],
                    });
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("cube_bind_group"),
                    layout: &bind_group_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms.as_entire_binding(),
                    }],
                });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("cube_pipeline_layout"),
                    bind_group_layouts: &[Some(&bind_group_layout)],
                    immediate_size: 0,
                });
                let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("cube"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_cube"),
                        buffers: &[],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_cube"),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: COLOR_FORMAT,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Less),
                        stencil: wgpu::StencilState::default(),
                        bias: wgpu::DepthBiasState::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: SAMPLE_COUNT,
                        ..wgpu::MultisampleState::default()
                    },
                    multiview_mask: None,
                    cache: None,
                });
                Ok(Self {
                    device,
                    queue,
                    device_generation: host.device_generation(),
                    description,
                    pipeline,
                    uniforms,
                    bind_group,
                    targets: None,
                })
            }

            /// Draws the cube into the texture of `size`, registering it with `host` the first
            /// time and replacing it when the size changed, and returns the texture's id.
            fn render(
                &mut self,
                host: &WgpuTextureHost,
                angle: f32,
                size: (u32, u32),
            ) -> Result<ExternalTextureId, UnsupportedExternalTexture> {
                let size = (size.0.max(1), size.1.max(1));
                let targets = match self.targets.take() {
                    Some(targets) if targets.size == size => targets,
                    previous => {
                        self.create_targets(host, size, previous.map(|old| old.registration))?
                    }
                };

                let uniforms = Uniforms::at(angle, size.0 as f32 / size.1 as f32);
                self.queue
                    .write_buffer(&self.uniforms, 0, &uniforms.to_bytes());
                let mut encoder =
                    self.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("cube"),
                        });
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("cube"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &targets.multisampled,
                            resolve_target: Some(&targets.resolved_view),
                            ops: wgpu::Operations {
                                // Transparent, so the row behind the viewport shows through.
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Discard,
                            },
                            depth_slice: None,
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &targets.depth,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Discard,
                            }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    });
                    pass.set_pipeline(&self.pipeline);
                    pass.set_bind_group(0, &self.bind_group, &[]);
                    pass.draw(0..36, 0..1);
                }
                self.queue.submit([encoder.finish()]);

                let id = targets.registration.id();
                self.targets = Some(targets);
                Ok(id)
            }

            /// Creates targets of `size`, and registers the resolved texture, or replaces the
            /// texture `registration` holds so the id the window paints stays the same.
            fn create_targets(
                &self,
                host: &WgpuTextureHost,
                size: (u32, u32),
                registration: Option<ExternalTextureRegistration>,
            ) -> Result<Targets, UnsupportedExternalTexture> {
                let texture = |label, format, sample_count, usage| {
                    self.device.create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: size.0,
                            height: size.1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    })
                };
                let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
                let multisampled =
                    texture("cube_multisampled", COLOR_FORMAT, SAMPLE_COUNT, attachment)
                        .create_view(&wgpu::TextureViewDescriptor::default());
                let depth = texture("cube_depth", DEPTH_FORMAT, SAMPLE_COUNT, attachment)
                    .create_view(&wgpu::TextureViewDescriptor::default());
                let resolved = texture(
                    "cube_resolved",
                    COLOR_FORMAT,
                    1,
                    attachment | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                let resolved_view = resolved.create_view(&wgpu::TextureViewDescriptor::default());
                let registration = match registration {
                    Some(registration) => {
                        registration.replace(&resolved)?;
                        registration
                    }
                    None => host.register(&resolved)?,
                };
                Ok(Targets {
                    size,
                    multisampled,
                    depth,
                    resolved_view,
                    registration,
                })
            }
        }

        const UNIFORM_SIZE: u64 = 2 * 16 * 4;

        /// The cube's transforms, laid out like the shader's `Uniforms`.
        struct Uniforms {
            clip_from_model: Matrix,
            world_from_model: Matrix,
        }

        impl Uniforms {
            fn at(angle: f32, aspect: f32) -> Self {
                let world_from_model =
                    Matrix::rotation_y(angle).times(&Matrix::rotation_x(angle * 0.7));
                let clip_from_world = Matrix::perspective(0.8, aspect, 0.1, 10.)
                    .times(&Matrix::translation(0., 0., -4.));
                Self {
                    clip_from_model: clip_from_world.times(&world_from_model),
                    world_from_model,
                }
            }

            fn to_bytes(&self) -> Vec<u8> {
                [&self.clip_from_model, &self.world_from_model]
                    .into_iter()
                    .flat_map(|matrix| matrix.0.iter().flatten())
                    .flat_map(|value| value.to_ne_bytes())
                    .collect()
            }
        }

        /// A 4 × 4 matrix stored by columns, as WGSL stores `mat4x4<f32>`.
        struct Matrix([[f32; 4]; 4]);

        impl Matrix {
            fn times(&self, other: &Matrix) -> Matrix {
                let mut product = [[0.; 4]; 4];
                for (column, product_column) in product.iter_mut().enumerate() {
                    for (row, value) in product_column.iter_mut().enumerate() {
                        *value = (0..4)
                            .map(|index| self.0[index][row] * other.0[column][index])
                            .sum();
                    }
                }
                Matrix(product)
            }

            fn rotation_x(angle: f32) -> Matrix {
                let (sin, cos) = angle.sin_cos();
                Matrix([
                    [1., 0., 0., 0.],
                    [0., cos, sin, 0.],
                    [0., -sin, cos, 0.],
                    [0., 0., 0., 1.],
                ])
            }

            fn rotation_y(angle: f32) -> Matrix {
                let (sin, cos) = angle.sin_cos();
                Matrix([
                    [cos, 0., -sin, 0.],
                    [0., 1., 0., 0.],
                    [sin, 0., cos, 0.],
                    [0., 0., 0., 1.],
                ])
            }

            fn translation(x: f32, y: f32, z: f32) -> Matrix {
                Matrix([
                    [1., 0., 0., 0.],
                    [0., 1., 0., 0.],
                    [0., 0., 1., 0.],
                    [x, y, z, 1.],
                ])
            }

            /// A right-handed perspective projection onto wgpu's depth range of 0 to 1.
            fn perspective(vertical_fov: f32, aspect: f32, near: f32, far: f32) -> Matrix {
                let focal = 1. / (vertical_fov / 2.).tan();
                let depth = far / (near - far);
                Matrix([
                    [focal / aspect, 0., 0., 0.],
                    [0., focal, 0., 0.],
                    [0., 0., depth, -1.],
                    [0., 0., depth * near, 0.],
                ])
            }
        }

        const CUBE_SHADER: &str = r#"
struct Uniforms {
    clip_from_model: mat4x4<f32>,
    world_from_model: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

var<private> NORMALS: array<vec3<f32>, 6> = array<vec3<f32>, 6>(
    vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-1.0, 0.0, 0.0),
    vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 0.0, -1.0),
);

var<private> COLORS: array<vec3<f32>, 6> = array<vec3<f32>, 6>(
    vec3<f32>(0.90, 0.20, 0.15), vec3<f32>(0.15, 0.55, 0.90),
    vec3<f32>(0.20, 0.75, 0.30), vec3<f32>(0.95, 0.75, 0.10),
    vec3<f32>(0.60, 0.30, 0.85), vec3<f32>(0.95, 0.45, 0.10),
);

var<private> CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
);

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec3<f32>,
}

@vertex
fn vs_cube(@builtin(vertex_index) index: u32) -> VertexOutput {
    let face = index / 6u;
    let normal = NORMALS[face];
    var tangent = vec3<f32>(0.0, 1.0, 0.0);
    if abs(normal.y) > 0.5 {
        tangent = vec3<f32>(1.0, 0.0, 0.0);
    }
    let bitangent = cross(normal, tangent);
    let corner = CORNERS[index % 6u];
    let position = normal + tangent * corner.x + bitangent * corner.y;

    let world_normal = (uniforms.world_from_model * vec4<f32>(normal, 0.0)).xyz;
    let light = normalize(vec3<f32>(0.4, 0.8, 1.0));
    let shade = 0.35 + 0.65 * max(dot(world_normal, light), 0.0);

    var out: VertexOutput;
    out.position = uniforms.clip_from_model * vec4<f32>(position, 1.0);
    out.color = COLORS[face] * shade;
    return out;
}

@fragment
fn fs_cube(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
"#;
    }
}

fn run_example(resize_every_frame: bool) {
    application().run(move |cx: &mut App| {
        if !example_support::load_fonts(cx) {
            return;
        }
        let bounds = Bounds::centered(None, size(px(720.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| cx.new(|_| ExternalTextureExample::new(resize_every_frame)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    env_logger::init();
    run_example(std::env::args().any(|argument| argument == "--resize-every-frame"));
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    run_example(false);
}
