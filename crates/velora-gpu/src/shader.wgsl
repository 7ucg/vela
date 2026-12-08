// Instanced axis-aligned rects. Each instance is a pixel-space rect (x0,y0,x1,y1)
// plus an RGBA color. The vertex shader expands 6 vertices into two triangles
// covering the rect, mapped to NDC with a Y flip so (0,0) is top-left — matching
// velora-engine's software rasterizer. The fragment shader writes the color
// unchanged (the target is non-sRGB, blending is REPLACE), so readback bytes
// equal the software raster's bytes.

struct Inst {
    @location(0) rect: vec4<f32>,  // x0, y0, x1, y1 in pixels
    @location(1) color: vec4<f32>, // rgba in 0..1
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

// canvas size in pixels, set via push-constant-free uniform
@group(0) @binding(0) var<uniform> canvas: vec2<f32>;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Inst) -> VsOut {
    // two triangles: (0,1,2) and (2,1,3) over corners 0=TL 1=TR 2=BL 3=BR
    var corner = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u);
    let c = corner[vi];
    let left = (c == 0u) || (c == 2u);
    let top = (c == 0u) || (c == 1u);
    let px = select(inst.rect.z, inst.rect.x, left);
    let py = select(inst.rect.w, inst.rect.y, top);
    // pixel -> NDC, Y flipped
    let ndc_x = px / canvas.x * 2.0 - 1.0;
    let ndc_y = 1.0 - py / canvas.y * 2.0;
    var out: VsOut;
    out.pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.color = inst.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
