# egui-wgpu, with the surface chosen by the application

This is `egui-wgpu` 0.37.0 as published on crates.io, with three changes, for an application
that draws its window in more than 8 bits a colour:

- `WgpuConfiguration::surface_format`: a hook, given the window's surface and the adapter,
  that returns the surface's format and colour space. `None` keeps egui's own choice, the
  first 8-bit format offered.
- The surface is configured with that colour space (`RenderState::target_color_space`).
- egui's dither, which is a step of an 8-bit target wide, is off for `Rgb10a2Unorm` and
  `Rgba16Float`.

egui writes its sRGB-encoded colours as they are to a format that is not `*Srgb`, so the
interface is right only in a colour space that takes sRGB-encoded values. The first commit is
the published crate unchanged; `git diff` against it shows every change. Upstream:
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
