//! ONNX Runtime backend for the PaddleOCR DB text detector.

use crate::db_postprocess::boxes_from_probmap;
use crate::types::{DetectionResult, DetectorConfig, TextDetector};
use anyhow::{anyhow, Result};
use image::DynamicImage;
use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;
use std::sync::Mutex;

/// ort uses a typed error `Error<R>` whose `R` (e.g. `SessionBuilder`) is not `Send`,
/// so it cannot convert into `anyhow::Error` via `?`. Funnel it through `Display`.
fn ort_err<R>(e: ort::Error<R>) -> anyhow::Error {
    anyhow!("ONNX Runtime error: {e}")
}

// PaddleOCR default normalization (ImageNet statistics), RGB order.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// PaddleOCR DB text detector running on ONNX Runtime.
///
/// `Session::run` requires `&mut`, so the session is behind a `Mutex`; this keeps
/// [`TextDetector::detect`] taking `&self` and makes the detector `Send + Sync`.
pub struct OnnxTextDetector {
    session: Mutex<Session>,
    input_name: String,
    output_name: String,
    config: DetectorConfig,
}

struct Preprocessed {
    /// NCHW float data, shape `[1, 3, resized_h, resized_w]`.
    data: Vec<f32>,
    resized_w: u32,
    resized_h: u32,
    orig_w: u32,
    orig_h: u32,
}

impl OnnxTextDetector {
    /// Load the detector from `config.model_path` and warm it up.
    pub fn new(config: DetectorConfig) -> Result<Self> {
        let mut builder = Session::builder()
            .map_err(ort_err)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(ort_err)?;
        if config.intra_threads > 0 {
            builder = builder
                .with_intra_threads(config.intra_threads)
                .map_err(ort_err)?;
        }
        let mut session = builder
            .commit_from_file(&config.model_path)
            .map_err(|e| anyhow!("loading ONNX model {}: {e}", config.model_path.display()))?;

        let input_name = session.inputs()[0].name().to_string();
        let output_name = session.outputs()[0].name().to_string();

        // warm up so the first real call isn't penalized by lazy initialization
        let _ = run_probmap(
            &mut session,
            &input_name,
            &output_name,
            &vec![0.0; 3 * 32 * 32],
            32,
            32,
        );

        Ok(Self {
            session: Mutex::new(session),
            input_name,
            output_name,
            config,
        })
    }

    /// Resize (keeping aspect ratio, sides rounded to a multiple of 32 and capped at
    /// `limit_side_len`), convert to RGB and normalize into NCHW float data.
    fn preprocess(&self, image: &DynamicImage) -> Preprocessed {
        let rgb = image.to_rgb8();
        let (orig_w, orig_h) = (rgb.width(), rgb.height());

        // Downscale the longest side to at most `limit_side_len` (rounded to a multiple of
        // 32, as the model requires); small images are left at native resolution. Callers
        // that need small text detected (e.g. the redaction pipeline) upscale beforehand.
        let limit = self.config.limit_side_len as f32;
        let max_side = orig_w.max(orig_h).max(1) as f32;
        let ratio = if max_side > limit {
            limit / max_side
        } else {
            1.0
        };
        let round32 = |v: u32| (((v as f32 * ratio / 32.0).round() as u32).max(1) * 32).max(32);
        let resized_w = round32(orig_w);
        let resized_h = round32(orig_h);

        let resized = image::imageops::resize(
            &rgb,
            resized_w,
            resized_h,
            image::imageops::FilterType::Triangle,
        );

        // NCHW, channel-planar
        let (w, h) = (resized_w as usize, resized_h as usize);
        let mut data = vec![0.0f32; 3 * h * w];
        for (x, y, px) in resized.enumerate_pixels() {
            let (x, y) = (x as usize, y as usize);
            for (c, (&mean, &std)) in MEAN.iter().zip(STD.iter()).enumerate() {
                let v = px[c] as f32 / 255.0;
                data[c * h * w + y * w + x] = (v - mean) / std;
            }
        }

        Preprocessed {
            data,
            resized_w,
            resized_h,
            orig_w,
            orig_h,
        }
    }
}

/// Run inference, returning the probability map as `(data, width, height)`.
fn run_probmap(
    session: &mut Session,
    input_name: &str,
    output_name: &str,
    data: &[f32],
    width: u32,
    height: u32,
) -> Result<(Vec<f32>, usize, usize)> {
    let input = Tensor::from_array(([1usize, 3, height as usize, width as usize], data.to_vec()))
        .map_err(ort_err)?;
    let outputs = session
        .run(ort::inputs![input_name => input])
        .map_err(ort_err)?;
    let (shape, out) = outputs[output_name]
        .try_extract_tensor::<f32>()
        .map_err(ort_err)?;
    let dims = shape.as_ref();
    let h = dims[dims.len() - 2] as usize;
    let w = dims[dims.len() - 1] as usize;
    Ok((out.to_vec(), w, h))
}

impl TextDetector for OnnxTextDetector {
    fn detect(&self, image: &DynamicImage) -> Result<DetectionResult> {
        let pre = self.preprocess(image);
        let (prob, w, h) = {
            let mut session = self.session.lock().expect("detector mutex poisoned");
            run_probmap(
                &mut session,
                &self.input_name,
                &self.output_name,
                &pre.data,
                pre.resized_w,
                pre.resized_h,
            )?
        };

        let scale_x = pre.orig_w as f32 / pre.resized_w as f32;
        let scale_y = pre.orig_h as f32 / pre.resized_h as f32;
        let boxes = boxes_from_probmap(&prob, w, h, &self.config, scale_x, scale_y);

        Ok(DetectionResult {
            has_text: !boxes.is_empty(),
            boxes,
            image_width: pre.orig_w,
            image_height: pre.orig_h,
        })
    }
}
