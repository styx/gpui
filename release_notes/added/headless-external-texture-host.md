gpui: Add `PlatformHeadlessRenderer::external_texture_host`, so windows drawn
by a headless renderer hand out its external texture host. The wgpu headless
renderer returns its `WgpuTextureHost`; Metal and Direct3D 11 return `None`.
