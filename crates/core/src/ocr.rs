//! Native Windows WinRT OCR (`Windows.Media.Ocr.OcrEngine`) — zero external models.
//! Provides fallback text + bounding-box detection when UI Automation trees are sparse.

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

use crate::capture::BgraImage;
use crate::types::OcrLine;

pub struct WinOcr {
    engine: OcrEngine,
}

impl WinOcr {
    pub fn new() -> Result<Self, String> {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| format!("ocr init (install a Windows OCR language pack if missing): {e}"))?;
        Ok(Self { engine })
    }

    pub fn recognize(&self, img: &BgraImage) -> Result<Vec<OcrLine>, String> {
        let writer = DataWriter::new().map_err(|e| format!("ocr DataWriter: {e}"))?;
        writer
            .WriteBytes(&img.pixels)
            .map_err(|e| format!("ocr WriteBytes: {e}"))?;
        let buffer = writer
            .DetachBuffer()
            .map_err(|e| format!("ocr DetachBuffer: {e}"))?;

        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            img.width as i32,
            img.height as i32,
            BitmapAlphaMode::Premultiplied,
        )
        .map_err(|e| format!("ocr SoftwareBitmap: {e}"))?;

        let async_op = self
            .engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| format!("ocr RecognizeAsync: {e}"))?;
        let result = async_op
            .join()
            .map_err(|e| format!("ocr wait: {e}"))?;

        let lines = result.Lines().map_err(|e| format!("ocr lines: {e}"))?;
        let mut out = Vec::new();
        for i in 0..lines.Size().unwrap_or(0) {
            let Ok(line) = lines.GetAt(i) else { continue };
            let text = line.Text().map(|s| s.to_string()).unwrap_or_default();
            if text.trim().is_empty() {
                continue;
            }
            let Ok(words) = line.Words() else { continue };
            let mut min_x = f32::MAX;
            let mut min_y = f32::MAX;
            let mut max_x = f32::MIN;
            let mut max_y = f32::MIN;
            for j in 0..words.Size().unwrap_or(0) {
                if let Ok(w) = words.GetAt(j) {
                    if let Ok(r) = w.BoundingRect() {
                        min_x = min_x.min(r.X);
                        min_y = min_y.min(r.Y);
                        max_x = max_x.max(r.X + r.Width);
                        max_y = max_y.max(r.Y + r.Height);
                    }
                }
            }
            let rect = if min_x < max_x && min_y < max_y {
                [
                    min_x.round() as i32,
                    min_y.round() as i32,
                    (max_x - min_x).round() as i32,
                    (max_y - min_y).round() as i32,
                ]
            } else {
                [0, 0, 0, 0]
            };
            out.push(OcrLine { text, rect });
        }
        Ok(out)
    }
}
