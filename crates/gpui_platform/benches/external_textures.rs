//! Compositing external textures: a 1920 × 1080 window tiled by 1, 4 or 16 viewports, as a 3D
//! viewport or video player paints them, each filled with a texture the size of its viewport.
//!
//! The `quads` cases paint an opaque quad in place of each texture, so subtracting their GPU
//! frame time from the `textures` cases' gives what compositing the textures costs.
//! `replaced` swaps each viewport's texture for another of the same size every frame, as a
//! viewport does when it renders into a pool of targets, which rebuilds its bind group.
//!
//! Only Linux composites external textures, so this benchmark is empty elsewhere.

cfg_select! {
    target_os = "linux" => {
        gpui::bench_main!(linux::benches);
    }
    _ => {
        fn main() {
            eprintln!("external textures are composited only on Linux; nothing to benchmark");
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{fmt, time::Duration};

    use gpui::{
        BenchAppContext, Bounds, Context, ExternalTextureOptions, IntoElement, Render, Window,
        canvas, fill, point, prelude::*, px, rgb, size,
    };
    use gpui_renderer_wgpu::{ExternalTextureRegistration, WgpuTextureHost, wgpu};

    /// The window's size in device pixels, which viewport textures match.
    const WINDOW: (f32, f32) = (1920., 1080.);

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Fill {
        Quads,
        Textures,
        Replaced,
    }

    struct Case {
        fill: Fill,
        viewports: u32,
    }

    impl fmt::Display for Case {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            let fill = match self.fill {
                Fill::Quads => "quads",
                Fill::Textures => "textures",
                Fill::Replaced => "replaced",
            };
            write!(formatter, "{fill}-{}", self.viewports)
        }
    }

    fn cases() -> Vec<Case> {
        [1, 4, 16]
            .into_iter()
            .flat_map(|viewports| {
                [Fill::Quads, Fill::Textures, Fill::Replaced].map(|fill| Case { fill, viewports })
            })
            .collect()
    }

    /// The columns and rows of a grid of `viewports` square-ish tiles.
    fn grid(viewports: u32) -> (u32, u32) {
        let columns = (viewports as f32).sqrt().ceil() as u32;
        (columns, viewports.div_ceil(columns))
    }

    /// A viewport's texture, and the one it alternates with in the `replaced` cases.
    struct Viewport {
        registration: ExternalTextureRegistration,
        textures: [wgpu::Texture; 2],
    }

    struct Viewports {
        fill: Fill,
        viewports: Vec<Viewport>,
        columns: u32,
        rows: u32,
        frame: usize,
    }

    impl Viewports {
        fn new(case: &Case, window: &Window) -> Self {
            let (columns, rows) = grid(case.viewports);
            let viewports = match case.fill {
                Fill::Quads => Vec::new(),
                Fill::Textures | Fill::Replaced => {
                    let host = window
                        .external_texture_host()
                        .expect("the wgpu headless renderer hands out a host");
                    let host = host
                        .as_any()
                        .downcast_ref::<WgpuTextureHost>()
                        .expect("the wgpu headless renderer's host");
                    let width = (WINDOW.0 / columns as f32) as u32;
                    let height = (WINDOW.1 / rows as f32) as u32;
                    (0..case.viewports)
                        .map(|_| {
                            let textures = [
                                viewport_texture(host, width, height),
                                viewport_texture(host, width, height),
                            ];
                            let registration = host
                                .register(&textures[0])
                                .expect("an Rgba8Unorm viewport texture is supported");
                            Viewport {
                                registration,
                                textures,
                            }
                        })
                        .collect()
                }
            };
            Self {
                fill: case.fill,
                viewports,
                columns,
                rows,
                frame: 0,
            }
        }

        fn advance(&mut self) {
            self.frame += 1;
            if self.fill == Fill::Replaced {
                for viewport in &self.viewports {
                    viewport
                        .registration
                        .replace(&viewport.textures[self.frame % 2])
                        .expect("the replacement matches the registered texture");
                }
            }
        }
    }

    fn viewport_texture(host: &WgpuTextureHost, width: u32, height: u32) -> wgpu::Texture {
        host.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("external_textures_bench_viewport"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    impl Render for Viewports {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let fill_with = self.fill;
            let (columns, rows) = (self.columns, self.rows);
            let ids: Vec<_> = self
                .viewports
                .iter()
                .map(|viewport| viewport.registration.id())
                .collect();
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let tile = size(
                        bounds.size.width / columns as f32,
                        bounds.size.height / rows as f32,
                    );
                    let tiles = (0..rows).flat_map(|row| {
                        (0..columns).map(move |column| {
                            Bounds::new(
                                bounds.origin
                                    + point(tile.width * column as f32, tile.height * row as f32),
                                tile,
                            )
                        })
                    });
                    match fill_with {
                        Fill::Quads => {
                            for tile in tiles {
                                window.paint_quad(fill(tile, rgb(0x336699)));
                            }
                        }
                        Fill::Textures | Fill::Replaced => {
                            for (tile, id) in tiles.zip(&ids) {
                                window.paint_external_texture(
                                    tile,
                                    *id,
                                    ExternalTextureOptions::default(),
                                );
                            }
                        }
                    }
                },
            )
            .size_full()
        }
    }

    #[gpui::bench(inputs = cases(), input_name = "viewports", group = "ExternalTextures")]
    fn composite(case: &Case, cx: &mut BenchAppContext) {
        let mut window = cx.add_empty_window();
        let scale_factor = window.update(|window, _| window.scale_factor());
        window.simulate_resize(size(
            px(WINDOW.0 / scale_factor),
            px(WINDOW.1 / scale_factor),
        ));
        let view = window.update(|window, cx| {
            let viewports = Viewports::new(case, window);
            window.replace_root(cx, |_, _| viewports)
        });
        cx.run_until_idle();
        window.update(|window, _| window.refresh());
        cx.run_until_idle();

        cx.bench_renderer(view.clone(), |viewports, window, cx| {
            viewports.advance();
            window.refresh();
            cx.notify();
        });

        window.update(|window, cx| {
            assert!(view.read(cx).frame > 0, "{case}: no frame was rendered");
            let scene = window.rendered_scene();
            let (textures, quads) = match case.fill {
                Fill::Quads => (0, case.viewports as usize),
                Fill::Textures | Fill::Replaced => (case.viewports as usize, 0),
            };
            assert_eq!(scene.external_textures.len(), textures, "{case}");
            assert_eq!(scene.quads.len(), quads, "{case}");
        });
    }

    gpui::bench_group! {
        name = benches;
        config = criterion::Criterion::default()
            .sample_size(10)
            .warm_up_time(Duration::from_millis(500))
            .measurement_time(Duration::from_secs(2))
            .without_plots();
        targets = composite
    }
}
