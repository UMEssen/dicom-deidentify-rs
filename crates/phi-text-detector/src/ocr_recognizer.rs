//! ONNX Runtime backend for the PaddleOCR CRNN+CTC text *recognizer*.
//!
//! Given a detected [`TextBox`], crops the region, runs the recognition model and
//! CTC-greedy-decodes the output into a string. Used to read detected text so a
//! sensitivity filter can decide whether to redact it.

use crate::types::TextBox;
use anyhow::{anyhow, Result};
use image::DynamicImage;
use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;
use std::path::Path;
use std::sync::Mutex;

const REC_HEIGHT: u32 = 48; // PP-OCRv4 recognition input height
const MAX_WIDTH: u32 = 2048; // guard against pathologically wide crops

fn ort_err<R>(e: ort::Error<R>) -> anyhow::Error {
    anyhow!("ONNX Runtime error: {e}")
}

/// A recognized string with a mean per-character confidence.
#[derive(Debug, Clone)]
pub struct Recognition {
    pub text: String,
    pub confidence: f32,
}

/// PaddleOCR text recognizer (CRNN + CTC) on ONNX Runtime.
pub struct OnnxTextRecognizer {
    session: Mutex<Session>,
    input_name: String,
    output_name: String,
    /// CTC charset: index 0 is the blank, then the dictionary, then a trailing space —
    /// matching PaddleOCR's `CTCLabelDecode` with `use_space_char = true`.
    charset: Vec<String>,
}

impl OnnxTextRecognizer {
    /// Load the recognizer from an ONNX model and a newline-delimited character dictionary.
    pub fn new(model_path: &Path, dict_path: &Path) -> Result<Self> {
        let session = Session::builder()
            .map_err(ort_err)?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(ort_err)?
            .commit_from_file(model_path)
            .map_err(|e| anyhow!("loading recognizer model {}: {e}", model_path.display()))?;

        let dict = std::fs::read_to_string(dict_path)
            .map_err(|e| anyhow!("reading dictionary {}: {e}", dict_path.display()))?;
        let mut charset = Vec::with_capacity(dict.lines().count() + 2);
        charset.push("\u{0}".to_string()); // blank
        charset.extend(dict.lines().map(|l| l.to_string()));
        charset.push(" ".to_string());

        let input_name = session.inputs()[0].name().to_string();
        let output_name = session.outputs()[0].name().to_string();

        Ok(Self {
            session: Mutex::new(session),
            input_name,
            output_name,
            charset,
        })
    }

    /// Recognize the text inside `bbox` of `image`.
    pub fn recognize(&self, image: &DynamicImage, bbox: &TextBox) -> Result<Recognition> {
        let (x0, y0, x1, y1) = bbox.aabb(image.width(), image.height());
        let crop = image.crop_imm(x0, y0, x1 - x0, y1 - y0).to_rgb8();

        // resize to fixed height, width preserving aspect ratio
        let aspect = crop.width().max(1) as f32 / crop.height().max(1) as f32;
        let width = ((REC_HEIGHT as f32 * aspect).round() as u32).clamp(8, MAX_WIDTH);
        let resized = image::imageops::resize(
            &crop,
            width,
            REC_HEIGHT,
            image::imageops::FilterType::Triangle,
        );

        // CRNN recognizers are trained on dark text over a light background. Burned-in
        // medical text is frequently the opposite (white on black), which yields garbage,
        // so invert crops whose background is dark.
        let mean: f32 = resized
            .pixels()
            .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
            .sum::<f32>()
            / (width * REC_HEIGHT) as f32;
        let invert = mean < 110.0;

        // normalize to [-1, 1], NCHW
        let (w, h) = (width as usize, REC_HEIGHT as usize);
        let mut data = vec![0f32; 3 * h * w];
        for (x, y, px) in resized.enumerate_pixels() {
            for c in 0..3 {
                let v = if invert { 255 - px[c] } else { px[c] };
                data[c * h * w + y as usize * w + x as usize] = (v as f32 / 255.0 - 0.5) / 0.5;
            }
        }

        let input = Tensor::from_array(([1usize, 3, h, w], data)).map_err(ort_err)?;
        let (timesteps, classes, logits) = {
            let mut session = self.session.lock().expect("recognizer mutex poisoned");
            let outputs = session
                .run(ort::inputs![self.input_name.as_str() => input])
                .map_err(ort_err)?;
            let (shape, vals) = outputs[self.output_name.as_str()]
                .try_extract_tensor::<f32>()
                .map_err(ort_err)?;
            let dims = shape.as_ref();
            (dims[1] as usize, dims[2] as usize, vals.to_vec())
        };

        Ok(self.ctc_decode(&logits, timesteps, classes))
    }

    /// CTC greedy decode: per timestep take the argmax class, collapse runs, drop blanks.
    fn ctc_decode(&self, logits: &[f32], timesteps: usize, classes: usize) -> Recognition {
        let mut text = String::new();
        let mut conf_sum = 0.0;
        let mut conf_n = 0usize;
        let mut prev = usize::MAX;
        for t in 0..timesteps {
            let row = &logits[t * classes..(t + 1) * classes];
            let (mut best_i, mut best_v) = (0usize, f32::NEG_INFINITY);
            for (i, &v) in row.iter().enumerate() {
                if v > best_v {
                    best_v = v;
                    best_i = i;
                }
            }
            if best_i != 0 && best_i != prev {
                if let Some(ch) = self.charset.get(best_i) {
                    text.push_str(ch);
                    conf_sum += best_v;
                    conf_n += 1;
                }
            }
            prev = best_i;
        }
        Recognition {
            text: text.trim().to_string(),
            confidence: if conf_n > 0 {
                conf_sum / conf_n as f32
            } else {
                0.0
            },
        }
    }
}
