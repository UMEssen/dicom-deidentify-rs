//! One-off: burn fake PHI text into CT_small's pixel data to make a positive DICOM
//! fixture (run locally; needs a system font). The result is committed so CI/tests need
//! no font:  cargo run -p phi-text-detector --example gen_burned_dicom
use ab_glyph::{Font, FontVec, Glyph, PxScale, ScaleFont};
use dicom_dictionary_std::tags;
use dicom_object::open_file;

#[allow(clippy::too_many_arguments)]
fn draw(
    buf: &mut [u16],
    cols: usize,
    rows: usize,
    font: &FontVec,
    text: &str,
    x0: f32,
    y0: f32,
    px: f32,
) {
    let scale = PxScale::from(px);
    let scaled = font.as_scaled(scale);
    let ascent = scaled.ascent();
    let mut caret = x0;
    // CT_small is signed 16-bit; the brightest stored value is i16::MAX, not u16::MAX
    // (0xFFFF would be -1 -> dark). This renders as white after windowing.
    let white = i16::MAX as u16;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        let g: Glyph = id.with_scale_and_position(scale, ab_glyph::point(caret, y0 + ascent));
        caret += scaled.h_advance(id);
        if let Some(outline) = font.outline_glyph(g) {
            let bb = outline.px_bounds();
            outline.draw(|gx, gy, cov| {
                if cov < 0.5 {
                    return;
                }
                let x = bb.min.x as i32 + gx as i32;
                let y = bb.min.y as i32 + gy as i32;
                if x >= 0 && y >= 0 && (x as usize) < cols && (y as usize) < rows {
                    buf[y as usize * cols + x as usize] = white;
                }
            });
        }
    }
}

fn main() -> anyhow::Result<()> {
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/CT_small.dcm");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/ct_with_text.dcm");
    let font = FontVec::try_from_vec(std::fs::read("/Library/Fonts/Arial Unicode.ttf")?)?;

    let mut obj = open_file(src)?;
    let cols = obj.element(tags::COLUMNS)?.value().to_int::<i64>()? as usize;
    let rows = obj.element(tags::ROWS)?.value().to_int::<i64>()? as usize;
    let src_px: Vec<u16> = obj
        .element(tags::PIXEL_DATA)?
        .value()
        .to_multi_int::<u16>()?;

    // Upscale the anatomy to a realistic 512x512 so burned-in text is a legible size,
    // then burn fake PHI at ~30px (CT_small itself is only 128px).
    let factor = 4usize;
    let (nc, nr) = (cols * factor, rows * factor);
    let mut px = vec![0u16; nc * nr];
    for y in 0..nr {
        for x in 0..nc {
            px[y * nc + x] = src_px[(y / factor) * cols + (x / factor)];
        }
    }

    draw(&mut px, nc, nr, &font, "DOE^JOHN", 8.0, 6.0, 34.0);
    draw(&mut px, nc, nr, &font, "MRN 00123456", 8.0, 44.0, 30.0);

    let vr = obj.element(tags::PIXEL_DATA)?.header().vr();
    obj.put(dicom_core::DataElement::new(
        tags::ROWS,
        dicom_core::VR::US,
        dicom_core::value::PrimitiveValue::from(nr as u16),
    ));
    obj.put(dicom_core::DataElement::new(
        tags::COLUMNS,
        dicom_core::VR::US,
        dicom_core::value::PrimitiveValue::from(nc as u16),
    ));
    obj.put(dicom_core::DataElement::new(
        tags::PIXEL_DATA,
        vr,
        dicom_core::value::PrimitiveValue::U16(px.into()),
    ));
    obj.write_to_file(out)?;
    println!("wrote {out} ({nc}x{nr})");
    Ok(())
}
