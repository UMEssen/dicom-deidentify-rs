//! Differentiable-Binarization (DB) post-processing.
//!
//! The detector emits a per-pixel text probability map. We binarize it, find connected
//! components, turn each into an (axis-aligned) box scored by its mean probability,
//! expand it a little ("unclip"), and rescale to the original image. Axis-aligned boxes
//! are enough for PHI *screening* — we care about "is there text here", not exact glyph
//! geometry.

use crate::types::{DetectorConfig, TextBox};

/// Extract text boxes from a DB probability map.
///
/// `prob` is row-major `height * width`, values in `[0, 1]`. `scale_x`/`scale_y` map a
/// coordinate in the (resized) map back to the original image.
pub fn boxes_from_probmap(
    prob: &[f32],
    width: usize,
    height: usize,
    cfg: &DetectorConfig,
    scale_x: f32,
    scale_y: f32,
) -> Vec<TextBox> {
    debug_assert_eq!(prob.len(), width * height);
    let bitmap: Vec<bool> = prob.iter().map(|&p| p >= cfg.bitmap_threshold).collect();

    let mut boxes = Vec::new();
    for comp in connected_components(&bitmap, width, height) {
        let (min_x, min_y, max_x, max_y, sum) = comp.bounds_and_sum(prob, width);
        let confidence = sum / comp.pixels as f32;
        if confidence < cfg.box_threshold {
            continue;
        }

        let box_w = (max_x - min_x + 1) as f32;
        let box_h = (max_y - min_y + 1) as f32;

        // reject boxes that are tiny in the *original* image
        if box_w * scale_x < cfg.min_box_size || box_h * scale_y < cfg.min_box_size {
            continue;
        }

        // expand ("unclip") symmetrically by (unclip_ratio - 1) of the box size
        let pad_x = box_w * (cfg.unclip_ratio - 1.0) * 0.5;
        let pad_y = box_h * (cfg.unclip_ratio - 1.0) * 0.5;
        let x0 = (min_x as f32 - pad_x).max(0.0);
        let y0 = (min_y as f32 - pad_y).max(0.0);
        let x1 = (max_x as f32 + 1.0 + pad_x).min(width as f32);
        let y1 = (max_y as f32 + 1.0 + pad_y).min(height as f32);

        let p = |x: f32, y: f32| (x * scale_x, y * scale_y);
        boxes.push(TextBox {
            points: [p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)],
            confidence,
        });
    }
    boxes
}

struct Component {
    indices: Vec<usize>,
    pixels: usize,
}

impl Component {
    /// Returns `(min_x, min_y, max_x, max_y, sum_of_prob)`.
    fn bounds_and_sum(&self, prob: &[f32], width: usize) -> (usize, usize, usize, usize, f32) {
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (usize::MAX, usize::MAX, 0, 0);
        let mut sum = 0.0;
        for &idx in &self.indices {
            let x = idx % width;
            let y = idx / width;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            sum += prob[idx];
        }
        (min_x, min_y, max_x, max_y, sum)
    }
}

/// 4-connected components of the `true` pixels, via iterative flood fill.
fn connected_components(bitmap: &[bool], width: usize, height: usize) -> Vec<Component> {
    let mut visited = vec![false; bitmap.len()];
    let mut comps = Vec::new();
    let mut stack = Vec::new();

    for start in 0..bitmap.len() {
        if !bitmap[start] || visited[start] {
            continue;
        }
        let mut indices = Vec::new();
        stack.push(start);
        visited[start] = true;
        while let Some(idx) = stack.pop() {
            indices.push(idx);
            let x = idx % width;
            let y = idx / width;
            let push = |nx: usize, ny: usize, stack: &mut Vec<usize>, visited: &mut [bool]| {
                let n = ny * width + nx;
                if bitmap[n] && !visited[n] {
                    visited[n] = true;
                    stack.push(n);
                }
            };
            if x > 0 {
                push(x - 1, y, &mut stack, &mut visited);
            }
            if x + 1 < width {
                push(x + 1, y, &mut stack, &mut visited);
            }
            if y > 0 {
                push(x, y - 1, &mut stack, &mut visited);
            }
            if y + 1 < height {
                push(x, y + 1, &mut stack, &mut visited);
            }
        }
        let pixels = indices.len();
        comps.push(Component { indices, pixels });
    }
    comps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> DetectorConfig {
        DetectorConfig {
            box_threshold: 0.5,
            bitmap_threshold: 0.3,
            min_box_size: 1.0,
            unclip_ratio: 1.0, // no expansion, easier to assert
            ..Default::default()
        }
    }

    /// A single high-probability rectangle becomes one box covering it.
    #[test]
    fn detects_one_rectangle() {
        let (w, h) = (20usize, 10usize);
        let mut prob = vec![0.0f32; w * h];
        for y in 2..5 {
            for x in 3..12 {
                prob[y * w + x] = 0.9;
            }
        }
        let boxes = boxes_from_probmap(&prob, w, h, &cfg(), 1.0, 1.0);
        assert_eq!(boxes.len(), 1);
        let b = &boxes[0];
        assert!(b.confidence > 0.8);
        assert_eq!(b.points[0], (3.0, 2.0)); // top-left
        assert_eq!(b.points[2], (12.0, 5.0)); // bottom-right (exclusive max+1)
    }

    #[test]
    fn empty_map_yields_no_boxes() {
        let boxes = boxes_from_probmap(&vec![0.0; 100], 10, 10, &cfg(), 1.0, 1.0);
        assert!(boxes.is_empty());
    }

    #[test]
    fn two_separate_regions_yield_two_boxes() {
        let (w, h) = (20usize, 10usize);
        let mut prob = vec![0.0f32; w * h];
        prob[w + 1] = 0.9; // region A (single px)
        prob[8 * w + 18] = 0.9; // region B (single px), far away
        let boxes = boxes_from_probmap(&prob, w, h, &cfg(), 1.0, 1.0);
        assert_eq!(boxes.len(), 2);
    }

    #[test]
    fn low_confidence_region_is_filtered() {
        let (w, h) = (10usize, 10usize);
        let mut prob = vec![0.0f32; w * h];
        // just above bitmap_threshold but below box_threshold
        for x in 2..6 {
            prob[5 * w + x] = 0.35;
        }
        let boxes = boxes_from_probmap(&prob, w, h, &cfg(), 1.0, 1.0);
        assert!(boxes.is_empty());
    }

    #[test]
    fn scale_maps_back_to_original_coordinates() {
        let (w, h) = (10usize, 10usize);
        let mut prob = vec![0.0f32; w * h];
        prob[5 * w + 5] = 0.9;
        let boxes = boxes_from_probmap(&prob, w, h, &cfg(), 2.0, 4.0);
        let b = &boxes[0];
        assert_eq!(b.points[0], (10.0, 20.0)); // 5*2, 5*4
    }
}
