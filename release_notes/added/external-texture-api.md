gpui: Add `Window::paint_external_texture` and `Window::external_texture_host`
for painting GPU textures that an element renders itself, such as a 3D
viewport, without copying them through the CPU. No renderer hands out an
`ExternalTextureHost` yet, so `external_texture_host` returns `None` on every
platform for now. `PrimitiveBatch` has a new `ExternalTextures` variant.
