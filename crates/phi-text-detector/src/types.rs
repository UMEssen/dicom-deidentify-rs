use std::path::PathBuf;

/// A detected text region (quadrilateral) in image pixel coordinates.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TextBox {
    /// The four corners, clockwise from top-left, in original image coordinates.
    pub points: [(f32, f32); 4],
    pub confidence: f32,
}

impl TextBox {
    /// Axis-aligned bounding box `(x0, y0, x1, y1)` clamped to `[0, width] x [0, height]`.
    pub fn aabb(&self, width: u32, height: u32) -> (u32, u32, u32, u32) {
        let xs = self.points.iter().map(|p| p.0);
        let ys = self.points.iter().map(|p| p.1);
        let x0 = xs.clone().fold(f32::INFINITY, f32::min).max(0.0);
        let y0 = ys.clone().fold(f32::INFINITY, f32::min).max(0.0);
        let x1 = self
            .points
            .iter()
            .map(|p| p.0)
            .fold(f32::NEG_INFINITY, f32::max)
            .min(width as f32);
        let y1 = self
            .points
            .iter()
            .map(|p| p.1)
            .fold(f32::NEG_INFINITY, f32::max)
            .min(height as f32);
        (
            x0.floor() as u32,
            y0.floor() as u32,
            x1.ceil().max(x0 + 1.0) as u32,
            y1.ceil().max(y0 + 1.0) as u32,
        )
    }
}

/// The outcome of running the text detector on a single image.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DetectionResult {
    pub has_text: bool,
    pub boxes: Vec<TextBox>,
    pub image_width: u32,
    pub image_height: u32,
}

/// Configuration for the ONNX DB text detector.
#[derive(Debug, Clone)]
pub struct DetectorConfig {
    /// Path to the PaddleOCR DB detector ONNX model.
    pub model_path: PathBuf,
    /// Longest side the image is resized to before inference (rounded to a multiple of 32).
    pub limit_side_len: u32,
    /// Minimum mean probability inside a region for it to count as a text box.
    pub box_threshold: f32,
    /// Probability above which a pixel is considered text when binarizing the map.
    pub bitmap_threshold: f32,
    /// Minimum box side length (in original pixels) to keep.
    pub min_box_size: f32,
    /// Ratio by which detected boxes are expanded ("unclip"), as a fraction of box size.
    pub unclip_ratio: f32,
    /// Number of intra-op threads for ONNX Runtime (0 = let the runtime decide).
    pub intra_threads: usize,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        // Recall-leaning defaults: for PHI screening, false negatives are worse than
        // false positives.
        DetectorConfig {
            model_path: PathBuf::from("models/ppocr_det.onnx"),
            limit_side_len: 960,
            box_threshold: 0.5,
            bitmap_threshold: 0.3,
            min_box_size: 3.0,
            unclip_ratio: 1.5,
            intra_threads: 0,
        }
    }
}

/// Anything that can detect text regions in an image. Keeps the public surface free of
/// ONNX-specific details and makes the detector swappable (and mockable in tests).
pub trait TextDetector {
    fn detect(&self, image: &image::DynamicImage) -> anyhow::Result<DetectionResult>;
}
