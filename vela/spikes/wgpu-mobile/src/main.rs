//! Host offscreen proof: render the quad and write it to a PNG.
//! Usage: `cargo run -- [out.png]`

fn main() {
    let (w, h) = (512u32, 512u32);
    let rgba = wgpu_mobile::render_quad_rgba(w, h);
    let path = std::env::args().nth(1).unwrap_or_else(|| "quad.png".into());

    let file = std::fs::File::create(&path).expect("create png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgba).unwrap();

    println!("wrote {path} ({w}x{h}, {} bytes)", rgba.len());
}
