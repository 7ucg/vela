// Instanced axis-aligned rects. Each instance is a pixel-space rect (x0,y0,x1,y1)
// plus an RGBA color. The vertex shader expands 6 vertices into two triangles
// covering the rect, mapped to NDC with a Y flip so (0,0) is top-left — matching
// velora-engine's software rasterizer. The fragment shader writes the color
// unchanged (the target is non-sRGB, blending is REPLACE), so readback bytes
// equal the software raster's bytes.
//
// An instance may also carry an SDF shape (shape.x: 0 = plain quad, 1 = rounded
// fill, 2 = border ring) with a corner radius and stroke width, plus the full
// shape rect `srect`. For those, the fragment discards any pixel whose centre
// falls outside the shape — a hard binary test identical to the CPU's
// `in_round_rect`, so no anti-aliasing creeps in and readback stays byte-exact.

struct Inst {
    @location(0) rect: vec4<f32>,  // quad draw bounds x0, y0, x1, y1 in pixels
    @location(1) color: vec4<f32>, // rgba in 0..1
    @location(2) shape: vec4<f32>, // kind, radius, stroke width, unused
    @location(3) srect: vec4<f32>, // full shape rect x, y, w, h
};

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) @interpolate(flat) shape: vec4<f32>,
    @location(2) @interpolate(flat) srect: vec4<f32>,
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
    out.shape = inst.shape;
    out.srect = inst.srect;
    return out;
}

// Mirror of velora-engine's `in_round_rect`: is the point inside the rect with
// rounded corners of radius `rad` (clamped to half the shorter side)? Binary,
// pixel-centre, no coverage — exactly the CPU test.
fn in_round_rect(p: vec2<f32>, r: vec4<f32>, rad: f32) -> bool {
    let w = r.z;
    let h = r.w;
    if (w <= 0.0 || h <= 0.0) { return false; }
    let x = r.x;
    let y = r.y;
    let radius = max(min(min(rad, w * 0.5), h * 0.5), 0.0);
    if (p.x < x || p.y < y || p.x >= x + w || p.y >= y + h) { return false; }
    let nx = clamp(p.x, x + radius, x + w - radius);
    let ny = clamp(p.y, y + radius, y + h - radius);
    let dx = p.x - nx;
    let dy = p.y - ny;
    return dx * dx + dy * dy <= radius * radius;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let kind = in.shape.x;
    // in.pos.xy is the fragment's framebuffer coordinate at the pixel centre
    // (integer index + 0.5), the same point the CPU rasterizer tests.
    let p = in.pos.xy;
    if (kind >= 0.5 && kind < 1.5) {
        // rounded fill
        if (!in_round_rect(p, in.srect, in.shape.y)) { discard; }
    } else if (kind >= 1.5) {
        // border ring: inside the outer rounded rect, outside the inner one
        let bw = max(in.shape.z, 0.0);
        let rad = in.shape.y;
        let outer = in_round_rect(p, in.srect, rad);
        let inner_rect = vec4<f32>(
            in.srect.x + bw,
            in.srect.y + bw,
            max(in.srect.z - 2.0 * bw, 0.0),
            max(in.srect.w - 2.0 * bw, 0.0),
        );
        let inner = in_round_rect(p, inner_rect, max(rad - bw, 0.0));
        if (!(outer && !inner)) { discard; }
    }
    return in.color;
}
