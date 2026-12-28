//! Reads VCB captchas with the bundled ONNX model.
use anyhow::{ensure, Context, Result};
use image::{GrayImage, ImageReader, Luma};
use std::io::Cursor;
use std::sync::{Arc, LazyLock};
use tract_onnx::prelude::*;

static MODEL: LazyLock<Result<Arc<TypedRunnableModel>>> = LazyLock::new(|| {
    let mut bytes = &include_bytes!("../../assets/vcb_captcha.onnx")[..];
    tract_onnx::onnx()
        .model_for_read(&mut bytes)?
        .with_input_fact(0, f32::fact([1, 160, 60, 1]).into())?
        .into_optimized()?
        .into_runnable()
});

fn axis(i: usize, src: u32, dst: usize) -> (u32, u32, f32) {
    let pos = ((i as f32 + 0.5) * src as f32 / dst as f32 - 0.5).max(0.0);
    let first = pos as u32;
    (first, (first + 1).min(src - 1), pos.fract())
}

fn resize(image: &GrayImage, x: usize, y: usize) -> f32 {
    let (left, right, dx) = axis(x, image.width(), 160);
    let (top, bottom, dy) = axis(y, image.height(), 60);
    let row = |y| {
        let sample = |x| image.get_pixel(x, y).0[0] as f32;
        sample(left) * (1.0 - dx) + sample(right) * dx
    };
    (row(top) * (1.0 - dy) + row(bottom) * dy).round() / 255.0
}

pub fn solve(image: &[u8]) -> Result<String> {
    let mut reader = ImageReader::new(Cursor::new(image)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    reader.limits(limits);
    let rgb = reader.decode().context("invalid image")?.into_rgb8();
    ensure!(rgb.width() > 0 && rgb.height() > 0, "invalid image");
    let gray = GrayImage::from_fn(rgb.width(), rgb.height(), |x, y| {
        let [r, g, b] = rgb.get_pixel(x, y).0.map(f32::from);
        Luma([(0.299 * r + 0.587 * g + 0.114 * b).round() as u8])
    });
    let input = tract_ndarray::Array4::from_shape_fn((1, 160, 60, 1), |(_, x, y, _)| resize(&gray, x, y));
    let model = MODEL
        .as_ref()
        .map_err(|e| anyhow::anyhow!("VCB captcha model: {e}"))?;
    let output = model.run(tvec!(input.into_tensor().into()))?;
    let scores = output
        .first()
        .context("Missing captcha output")?
        .to_plain_array_view::<f32>()?;
    let mut text = String::new();
    let mut prev = None;
    for row in scores.rows() {
        let index = row
            .iter()
            .enumerate()
            .rev() // NumPy picks the first maximum on ties.
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(i, _)| i);
        if index != prev {
            if let Some(i @ 2..=11) = index {
                text.push(char::from(b'0' + i as u8 - 2));
                if text.len() == 5 {
                    break;
                }
            }
        }
        prev = index;
    }
    ensure!(text.len() == 5, "Captcha value is invalid");
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_captcha_and_invalid_bytes() {
        assert_eq!(
            solve(include_bytes!("../../tests/data/captcha_91136.jpg")).unwrap(),
            "91136"
        );
        assert!(solve(b"not an image").is_err());
    }
}
