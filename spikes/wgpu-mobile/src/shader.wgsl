// Spike shader: draw a centered quad with a vertical gradient.
// Quad is generated from vertex_index — no vertex buffer needed.

struct VsOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
  var p = array<vec2<f32>, 6>(
    vec2<f32>(-0.6, -0.6), vec2<f32>( 0.6, -0.6), vec2<f32>( 0.6,  0.6),
    vec2<f32>(-0.6, -0.6), vec2<f32>( 0.6,  0.6), vec2<f32>(-0.6,  0.6),
  );
  let xy = p[vi];
  var out: VsOut;
  out.pos = vec4<f32>(xy, 0.0, 1.0);
  out.uv = xy * 0.5 + vec2<f32>(0.5, 0.5);
  return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  // teal -> indigo gradient, so it is obviously GPU-shaded
  let c = mix(vec3<f32>(0.0, 0.8, 0.7), vec3<f32>(0.3, 0.2, 0.9), in.uv.y);
  return vec4<f32>(c, 1.0);
}
