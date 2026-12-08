# egui-wgpu, with the surface chosen by the application

This is `egui-wgpu` 0.37.0 as published on crates.io, with five changes, for an application
that draws its window in more than 8 bits a colour, or in HDR:

- `WgpuConfiguration::surface_format`: a hook, given the window's surface and the adapter,
  that returns a `SurfaceChoice`: the surface's format and colour space, and whether egui is
  drawn into a layer. `None` keeps egui's own choice, the first 8-bit format offered.
- The surface is configured with that colour space (`RenderState::target_color_space`).
- egui's dither, which is a step of an 8-bit target wide, is off for `Rgb10a2Unorm` and
  `Rgba16Float`, and in a layer.
- `WgpuConfiguration::presenter`: when the choice asks for a layer (`SurfaceChoice::layer`,
  such as `Rgba8Unorm`) and a presenter is given, egui is drawn into a layer of that format,
  the window's size, cleared to transparent whatever the clear colour, so that its colours
  are premultiplied by its alpha. The presenter is then called once a frame, in the same
  command encoder, with the layer's view and the surface texture's, and draws the surface
  itself. `RenderState` names both formats: `target_format`, the layer's, which egui's
  pipelines and every pipeline drawn in egui's pass are built for, and `surface_format`;
  `layered` says which it is. A layer asked with no presenter is an error, logged once, and
  egui is drawn onto the surface. With MSAA the layer is the resolve target. A screenshot
  taken while layered is of the layer alone. Not on the web.
- `WgpuConfiguration::surface_watch`: a hook given each window's viewport, its surface and
  the adapter once a frame, before the frame is drawn, so that the application can read what
  the system says of the window's display while it is open (`Surface::display_hdr_info`).
  The hook decides how often to ask; the fork asks nothing itself. Not on the web.

Drawn onto the surface, egui writes its sRGB-encoded colours as they are to a format that is
not `*Srgb`, so the interface is right only in a colour space that takes sRGB-encoded values;
drawn into a layer, it is the presenter's to place them. The first commit is the published
crate unchanged; `git diff` against it shows every change. Upstream:
<https://github.com/emilk/egui>, under its licences (MIT or Apache-2.0).

The crate's own README follows.

---

# egui-wgpu

[![Latest version](https://img.shields.io/crates/v/egui-wgpu.svg)](https://crates.io/crates/egui-wgpu)
[![Documentation](https://docs.rs/egui-wgpu/badge.svg)](https://docs.rs/egui-wgpu)
![MIT](https://img.shields.io/badge/license-MIT-blue.svg)
![Apache](https://img.shields.io/badge/license-Apache-blue.svg)

This crates provides bindings between [`egui`](https://github.com/emilk/egui) and [wgpu](https://crates.io/crates/wgpu).

This was originally hosted at https://github.com/hasenbanck/egui_wgpu_backend
