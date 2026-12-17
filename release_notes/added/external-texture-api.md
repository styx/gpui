gpui: Add `Window::paint_external_texture` and `Window::external_texture_host`
for painting GPU textures that an element renders itself, such as a 3D
viewport, without copying them through the CPU. X11 and Wayland windows hand
out a `gpui_renderer_wgpu::WgpuTextureHost`; on other platforms
`external_texture_host` returns `None` for now. `PrimitiveBatch` has a new
`ExternalTextures` variant.
