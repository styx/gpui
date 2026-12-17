gpui_renderer_wgpu: Add `WgpuTextureHost`, which shares the renderer's wgpu
device and queue and registers textures for `Window::paint_external_texture`,
and `WgpuContext::request_optional_features` to create devices with extra
features where the adapter supports them.
