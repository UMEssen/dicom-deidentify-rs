//! One-off: generate the committed test fixtures (run locally; needs a system font).
//!   cargo run -p phi-text-detector --example gen_fixtures
use ab_glyph::{Font, FontVec, Glyph, PxScale, ScaleFont};
use image::{Rgb, RgbImage};

fn draw_text(img: &mut RgbImage, font: &FontVec, text: &str, x0: f32, y0: f32, px: f32) {
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let ascent = scaled.ascent();
    let mut caret = x0;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        let glyph: Glyph = id.with_scale_and_position(scale, ab_glyph::point(caret, y0 + ascent));
        caret += scaled.h_advance(id);
        if let Some(outline) = font.outline_glyph(glyph) {
            let bb = outline.px_bounds();
            outline.draw(|gx, gy, cov| {
                let x = bb.min.x as i32 + gx as i32;
                let y = bb.min.y as i32 + gy as i32;
                if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
                    let p = img.get_pixel_mut(x as u32, y as u32);
                    let v = (p[0] as f32 * (1.0 - cov)) as u8; // black text on current bg
                    *p = Rgb([v, v, v]);
                }
            });
        }
    }
}

fn main() -> anyhow::Result<()> {
    let font_path = "/Library/Fonts/Arial Unicode.ttf";
    let font = FontVec::try_from_vec(std::fs::read(font_path)?)?;
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data");

    // positive: white background with several lines of fake PHI text
    let mut pos = RgbImage::from_pixel(420, 160, Rgb([255, 255, 255]));
    draw_text(&mut pos, &font, "PATIENT: DOE^JOHN", 12.0, 12.0, 28.0);
    draw_text(&mut pos, &font, "MRN 00123456  ACC 99887", 12.0, 52.0, 26.0);
    draw_text(
        &mut pos,
        &font,
        "2020-07-01  GENERAL HOSPITAL",
        12.0,
        92.0,
        24.0,
    );
    pos.save(format!("{out}/positive_text.png"))?;

    // negative: smooth radial gradient (anatomy-like), no text
    let (w, h) = (320u32, 240u32);
    let mut neg = RgbImage::new(w, h);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let maxd = (cx * cx + cy * cy).sqrt();
    for (x, y, p) in neg.enumerate_pixels_mut() {
        let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
        let v = (220.0 * (1.0 - d / maxd)) as u8;
        *p = Rgb([v, v, v]);
    }
    neg.save(format!("{out}/negative_no_text.png"))?;

    println!("wrote fixtures to {out}");
    Ok(())
}
