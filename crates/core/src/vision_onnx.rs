//! On-Device Vision & Perception Engine (Phase 2):
//! - OmniParser v2 `icon_detect` YOLO ONNX (detects buttons, search bars, unlabelled icons)
//! - Official PP-OCRv5 Mobile ONNX (`det` + `rec` + CTC dictionary, ~20 MB total)
//! - Video-OCR inspired `8x4` dirty-tile frame-diff cache (0ms on static frames, partial ROI on small updates)
//! - Automatic DirectML GPU acceleration on Windows with graceful CPU & WinRT OCR fallback.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ort::environment::Environment;
use ort::ep::DirectML;
use ort::session::Session;
use ort::value::Tensor;
use serde::{Deserialize, Serialize};

use crate::capture::BgraImage;
use crate::types::{OcrLine, UiElement};

pub const ICON_DETECT_FILE: &str = "icon_detect.onnx";
pub const OCR_DET_FILE: &str = "ppocr_v5_det.onnx";
pub const OCR_REC_FILE: &str = "ppocr_v5_rec.onnx";
pub const OCR_DICT_FILE: &str = "ppocr_v5_dict.txt";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisionModelStatus {
    pub models_dir: String,
    pub icon_detect_ready: bool,
    pub ocr_det_ready: bool,
    pub ocr_rec_ready: bool,
    pub dict_ready: bool,
    pub ready_all: bool,
    pub provider: String,
    pub total_mb: f32,
}

#[derive(Debug, Clone)]
pub struct DetectedIcon {
    pub rect: [i32; 4], // [x, y, w, h] in frame pixels
    pub confidence: f32,
}

#[derive(Debug, Clone, Default)]
pub struct VisionOutput {
    pub icons: Vec<DetectedIcon>,
    pub ocr_lines: Vec<OcrLine>,
    pub cache_hit: bool,
    pub partial_roi: bool,
    pub icon_ms: u64,
    pub ocr_ms: u64,
}

pub fn models_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let dir = base.join("WinCUA").join("models");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn model_status(provider: &str) -> VisionModelStatus {
    let dir = models_dir();
    let check = |name: &str, min_bytes: u64| -> (bool, u64) {
        match fs::metadata(dir.join(name)) {
            Ok(m) if m.len() >= min_bytes => (true, m.len()),
            _ => (false, 0),
        }
    };
    let (icon_ok, s1) = check(ICON_DETECT_FILE, 1_000_000);
    let (det_ok, s2) = check(OCR_DET_FILE, 500_000);
    let (rec_ok, s3) = check(OCR_REC_FILE, 500_000);
    let (dict_ok, s4) = check(OCR_DICT_FILE, 2_000);
    let total_mb = ((s1 + s2 + s3 + s4) as f64 / (1024.0 * 1024.0)) as f32;

    VisionModelStatus {
        models_dir: dir.to_string_lossy().into_owned(),
        icon_detect_ready: icon_ok,
        ocr_det_ready: det_ok,
        ocr_rec_ready: rec_ok,
        dict_ready: dict_ok,
        ready_all: icon_ok && det_ok && rec_ok && dict_ok,
        provider: provider.to_string(),
        total_mb: (total_mb * 10.0).round() / 10.0,
    }
}

fn download_with_fallback(urls: &[&str], dst: &Path) -> Result<usize, String> {
    let client = reqwest::blocking::Client::builder()
        .http1_only()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(180))
        .user_agent("WinCUA/0.3")
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let mut last_err = String::new();
    for url in urls {
        match client.get(*url).send() {
            Ok(resp) if resp.status().is_success() => match resp.bytes() {
                Ok(bytes) if bytes.len() > 1000 => {
                    let tmp = dst.with_extension("tmp");
                    fs::write(&tmp, &bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
                    fs::rename(&tmp, dst).map_err(|e| format!("rename {}: {e}", dst.display()))?;
                    return Ok(bytes.len());
                }
                Ok(bytes) => last_err = format!("{url}: response too small ({} bytes)", bytes.len()),
                Err(e) => last_err = format!("{url}: read body error: {e}"),
            },
            Ok(resp) => last_err = format!("{url}: HTTP {}", resp.status().as_u16()),
            Err(e) => last_err = format!("{url}: {e}"),
        }
    }
    Err(last_err)
}

fn extract_dict_from_yml(yml_text: &str) -> Vec<String> {
    let mut chars = Vec::new();
    let mut in_dict = false;
    for line in yml_text.lines() {
        if line.trim().starts_with("character_dict:") {
            in_dict = true;
            continue;
        }
        if in_dict {
            let s = line.trim_start();
            if let Some(rest) = s.strip_prefix("- ") {
                let val = if rest.len() >= 2
                    && ((rest.starts_with('\'') && rest.ends_with('\''))
                        || (rest.starts_with('"') && rest.ends_with('"')))
                {
                    rest[1..rest.len() - 1].replace("''", "'")
                } else {
                    rest.to_string()
                };
                chars.push(val);
            } else if !s.is_empty() && !s.starts_with('#') {
                break;
            }
        }
    }
    chars
}

/// Download OmniParser v2 `icon_detect` + official PP-OCRv5 Mobile ONNX models into `%APPDATA%\WinCUA\models`.
pub fn download_vision_models() -> Result<VisionModelStatus, String> {
    let dir = models_dir();
    let items: &[(&str, u64, &[&str])] = &[
        (
            ICON_DETECT_FILE,
            1_000_000,
            &[
                "https://hf-mirror.com/onnx-community/OmniParser-v2.0_icon_detect/resolve/main/onnx/model.onnx",
                "https://huggingface.co/onnx-community/OmniParser-v2.0_icon_detect/resolve/main/onnx/model.onnx",
            ],
        ),
        (
            OCR_DET_FILE,
            500_000,
            &[
                "https://hf-mirror.com/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/main/inference.onnx",
                "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/main/inference.onnx",
            ],
        ),
        (
            OCR_REC_FILE,
            500_000,
            &[
                "https://hf-mirror.com/PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/main/inference.onnx",
                "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/main/inference.onnx",
            ],
        ),
    ];

    for (fname, min_bytes, urls) in items {
        let dst = dir.join(fname);
        let exists_ok = fs::metadata(&dst).map(|m| m.len() >= *min_bytes).unwrap_or(false);
        if !exists_ok {
            download_with_fallback(urls, &dst)?;
        }
    }

    let dict_dst = dir.join(OCR_DICT_FILE);
    if !fs::metadata(&dict_dst).map(|m| m.len() >= 2_000).unwrap_or(false) {
        let yml_dst = dir.join("ppocr_v5_rec_infer.yml");
        let yml_urls = [
            "https://hf-mirror.com/PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/main/inference.yml",
            "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/main/inference.yml",
        ];
        if download_with_fallback(&yml_urls, &yml_dst).is_ok() {
            if let Ok(text) = fs::read_to_string(&yml_dst) {
                let chars = extract_dict_from_yml(&text);
                if chars.len() > 1000 {
                    let _ = fs::write(&dict_dst, chars.join("\n") + "\n");
                }
            }
        }
        if !fs::metadata(&dict_dst).map(|m| m.len() >= 2_000).unwrap_or(false) {
            let fallback_urls = [
                "https://hf-mirror.com/monkt/paddleocr-onnx/resolve/main/languages/chinese/dict.txt",
                "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/chinese/dict.txt",
            ];
            download_with_fallback(&fallback_urls, &dict_dst)?;
        }
    }

    Ok(model_status("ready"))
}

// ============================================================================
// Video-OCR Inspired 8x4 Dirty-Tile Frame-Diff Cache
// ============================================================================

const TILE_COLS: usize = 8;
const TILE_ROWS: usize = 4;
const TILE_COUNT: usize = TILE_COLS * TILE_ROWS;

#[derive(Default)]
struct DirtyTileCache {
    width: u32,
    height: u32,
    hashes: [u64; TILE_COUNT],
    valid: bool,
    icons: Vec<DetectedIcon>,
    ocr_lines: Vec<OcrLine>,
}

fn compute_tile_hashes(img: &BgraImage) -> [u64; TILE_COUNT] {
    let mut hashes = [0xcbf2_9ce4_8422_2325u64; TILE_COUNT];
    let w = img.width as usize;
    let h = img.height as usize;
    if w == 0 || h == 0 {
        return hashes;
    }
    let step_x = (w / 128).max(2);
    let step_y = (h / 72).max(2);

    for ty in 0..TILE_ROWS {
        let y0 = ty * h / TILE_ROWS;
        let y1 = (ty + 1) * h / TILE_ROWS;
        for tx in 0..TILE_COLS {
            let x0 = tx * w / TILE_COLS;
            let x1 = (tx + 1) * w / TILE_COLS;
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            let mut y = y0;
            while y < y1 {
                let row_off = y * w;
                let mut x = x0;
                while x < x1 {
                    let idx = (row_off + x) * 4;
                    if idx + 3 < img.pixels.len() {
                        // Quantize slightly (>> 2) to ignore minor JPEG/subpixel flicker
                        let packed = ((img.pixels[idx] as u64 >> 2) << 16)
                            | ((img.pixels[idx + 1] as u64 >> 2) << 8)
                            | (img.pixels[idx + 2] as u64 >> 2);
                        hash ^= packed;
                        hash = hash.wrapping_mul(0x0100_0000_01b3);
                    }
                    x += step_x;
                }
                y += step_y;
            }
            hashes[ty * TILE_COLS + tx] = hash;
        }
    }
    hashes
}

fn crop_bgra(img: &BgraImage, rect: [i32; 4]) -> BgraImage {
    let x0 = rect[0].clamp(0, img.width as i32) as usize;
    let y0 = rect[1].clamp(0, img.height as i32) as usize;
    let x1 = (rect[0] + rect[2]).clamp(0, img.width as i32) as usize;
    let y1 = (rect[1] + rect[3]).clamp(0, img.height as i32) as usize;
    let cw = x1.saturating_sub(x0).max(1);
    let ch = y1.saturating_sub(y0).max(1);
    let mut pixels = vec![0u8; cw * ch * 4];
    let src_w = img.width as usize;
    for dy in 0..ch {
        let src_start = ((y0 + dy) * src_w + x0) * 4;
        let dst_start = dy * cw * 4;
        let copy_len = (cw * 4).min(img.pixels.len().saturating_sub(src_start));
        pixels[dst_start..dst_start + copy_len].copy_from_slice(&img.pixels[src_start..src_start + copy_len]);
    }
    BgraImage {
        width: cw as u32,
        height: ch as u32,
        pixels,
    }
}

fn rect_intersects(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] < b[0] + b[2] && a[0] + a[2] > b[0] && a[1] < b[1] + b[3] && a[1] + a[3] > b[1]
}

fn rect_iou(a: [i32; 4], b: [i32; 4]) -> f32 {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    if x2 <= x1 || y2 <= y1 {
        return 0.0;
    }
    let inter = (x2 - x1) as f32 * (y2 - y1) as f32;
    let area_a = (a[2].max(1) as f32) * (a[3].max(1) as f32);
    let area_b = (b[2].max(1) as f32) * (b[3].max(1) as f32);
    inter / (area_a + area_b - inter).max(1.0)
}

fn rect_overlap_ratio(inner: [i32; 4], outer: [i32; 4]) -> f32 {
    let x1 = inner[0].max(outer[0]);
    let y1 = inner[1].max(outer[1]);
    let x2 = (inner[0] + inner[2]).min(outer[0] + outer[2]);
    let y2 = (inner[1] + inner[3]).min(outer[1] + outer[3]);
    if x2 <= x1 || y2 <= y1 {
        return 0.0;
    }
    let inter = (x2 - x1) as f32 * (y2 - y1) as f32;
    let area = (inner[2].max(1) as f32) * (inner[3].max(1) as f32);
    inter / area
}

// ============================================================================
// ONNX Runtime Vision Engine (DirectML GPU + CPU fallback)
// ============================================================================

pub struct OnnxVisionEngine {
    icon_session: Option<Session>,
    ocr_det_session: Option<Session>,
    ocr_rec_session: Option<Session>,
    dict: Vec<String>,
    provider: String,
    cache: DirtyTileCache,
}

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

fn ort_env() -> Result<&'static Environment, String> {
    ORT_ENV
        .get_or_init(|| {
            ort::init()
                .with_name("win-cua")
                .build()
                .map_err(|e| format!("ort init: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn build_session(path: &Path, use_directml: bool) -> Result<(Session, &'static str), String> {
    let env = ort_env()?;
    if use_directml {
        if let Ok(builder) = Session::builder(env) {
            if let Ok(mut b2) = builder.with_execution_providers([DirectML::default().build()]) {
                if let Ok(sess) = b2.commit_from_file(path) {
                    return Ok((sess, "DirectML"));
                }
            }
        }
    }
    let sess = Session::builder(env)
        .map_err(|e| format!("ort builder: {e}"))?
        .with_intra_threads(4)
        .map_err(|e| format!("ort threads: {e}"))?
        .commit_from_file(path)
        .map_err(|e| format!("ort load {}: {e}", path.display()))?;
    Ok((sess, "CPU"))
}

impl OnnxVisionEngine {
    /// Load any available local ONNX models from `%APPDATA%\WinCUA\models`.
    /// Never fails startup: missing models simply leave that sub-engine as `None`.
    pub fn try_load() -> Self {
        let dir = models_dir();
        let mut provider = "none".to_string();

        let icon_session = {
            let p = dir.join(ICON_DETECT_FILE);
            if p.exists() {
                match build_session(&p, true) {
                    Ok((s, ep)) => {
                        provider = ep.to_string();
                        Some(s)
                    }
                    Err(_) => None,
                }
            } else {
                None
            }
        };

        let ocr_det_session = {
            let p = dir.join(OCR_DET_FILE);
            if p.exists() {
                match build_session(&p, true) {
                    Ok((s, ep)) => {
                        if provider == "none" {
                            provider = ep.to_string();
                        }
                        Some(s)
                    }
                    Err(_) => None,
                }
            } else {
                None
            }
        };

        let ocr_rec_session = {
            let p = dir.join(OCR_REC_FILE);
            if p.exists() {
                match build_session(&p, true) {
                    Ok((s, ep)) => {
                        if provider == "none" {
                            provider = ep.to_string();
                        }
                        Some(s)
                    }
                    Err(_) => None,
                }
            } else {
                None
            }
        };

        let dict: Vec<String> = fs::read_to_string(dir.join(OCR_DICT_FILE))
            .ok()
            .map(|s| s.lines().map(|l| l.trim_end_matches('\r').to_string()).collect())
            .unwrap_or_default();

        Self {
            icon_session,
            ocr_det_session,
            ocr_rec_session,
            dict,
            provider,
            cache: DirtyTileCache::default(),
        }
    }

    pub fn has_icon_detect(&self) -> bool {
        self.icon_session.is_some()
    }

    pub fn has_ocr(&self) -> bool {
        self.ocr_det_session.is_some() && self.ocr_rec_session.is_some() && !self.dict.is_empty()
    }

    pub fn status(&self) -> VisionModelStatus {
        model_status(&self.provider)
    }

    /// Analyze a frame with Video-OCR dirty-tile incremental caching!
    pub fn analyze(&mut self, img: &BgraImage, run_icons: bool, run_ocr: bool) -> VisionOutput {
        if (!run_icons || !self.has_icon_detect()) && (!run_ocr || !self.has_ocr()) {
            return VisionOutput::default();
        }

        let new_hashes = compute_tile_hashes(img);
        if self.cache.valid && self.cache.width == img.width && self.cache.height == img.height {
            let mut dirty_tiles = Vec::new();
            for i in 0..TILE_COUNT {
                if self.cache.hashes[i] != new_hashes[i] {
                    dirty_tiles.push(i);
                }
            }

            // 1) Static frame -> 0ms instant cache hit!
            if dirty_tiles.is_empty() {
                return VisionOutput {
                    icons: if run_icons { self.cache.icons.clone() } else { Vec::new() },
                    ocr_lines: if run_ocr { self.cache.ocr_lines.clone() } else { Vec::new() },
                    cache_hit: true,
                    partial_roi: false,
                    icon_ms: 0,
                    ocr_ms: 0,
                };
            }

            // 2) Small localized change (1..=8 tiles) -> run ONNX ONLY on dirty bounding ROI & merge!
            if dirty_tiles.len() <= 8 {
                let mut min_tx = TILE_COLS;
                let mut max_tx = 0usize;
                let mut min_ty = TILE_ROWS;
                let mut max_ty = 0usize;
                for &ti in &dirty_tiles {
                    let tx = ti % TILE_COLS;
                    let ty = ti / TILE_COLS;
                    min_tx = min_tx.min(tx);
                    max_tx = max_tx.max(tx);
                    min_ty = min_ty.min(ty);
                    max_ty = max_ty.max(ty);
                }
                let margin = 24i32;
                let rx0 = ((min_tx * img.width as usize / TILE_COLS) as i32 - margin).max(0);
                let ry0 = ((min_ty * img.height as usize / TILE_ROWS) as i32 - margin).max(0);
                let rx1 = (((max_tx + 1) * img.width as usize / TILE_COLS) as i32 + margin).min(img.width as i32);
                let ry1 = (((max_ty + 1) * img.height as usize / TILE_ROWS) as i32 + margin).min(img.height as i32);
                let dirty_rect = [rx0, ry0, (rx1 - rx0).max(16), (ry1 - ry0).max(16)];
                let roi_img = crop_bgra(img, dirty_rect);

                let t_i = Instant::now();
                let mut merged_icons = self.cache.icons.clone();
                let mut icon_ms = 0u64;
                if run_icons && self.has_icon_detect() {
                    merged_icons.retain(|ic| !rect_intersects(ic.rect, dirty_rect));
                    if let Ok(mut roi_icons) = self.detect_icons_raw(&roi_img) {
                        for ic in &mut roi_icons {
                            ic.rect[0] += dirty_rect[0];
                            ic.rect[1] += dirty_rect[1];
                        }
                        merged_icons.extend(roi_icons);
                    }
                    icon_ms = t_i.elapsed().as_millis() as u64;
                }

                let t_o = Instant::now();
                let mut merged_ocr = self.cache.ocr_lines.clone();
                let mut ocr_ms = 0u64;
                if run_ocr && self.has_ocr() {
                    merged_ocr.retain(|l| !rect_intersects(l.rect, dirty_rect));
                    if let Ok(mut roi_ocr) = self.recognize_text_raw(&roi_img) {
                        for l in &mut roi_ocr {
                            l.rect[0] += dirty_rect[0];
                            l.rect[1] += dirty_rect[1];
                        }
                        merged_ocr.extend(roi_ocr);
                    }
                    ocr_ms = t_o.elapsed().as_millis() as u64;
                }

                self.cache.hashes = new_hashes;
                self.cache.icons = merged_icons.clone();
                self.cache.ocr_lines = merged_ocr.clone();

                return VisionOutput {
                    icons: if run_icons { merged_icons } else { Vec::new() },
                    ocr_lines: if run_ocr { merged_ocr } else { Vec::new() },
                    cache_hit: false,
                    partial_roi: true,
                    icon_ms,
                    ocr_ms,
                };
            }
        }

        // 3) Full-frame ONNX inference
        let t_i = Instant::now();
        let icons = if run_icons && self.has_icon_detect() {
            self.detect_icons_raw(img).unwrap_or_default()
        } else {
            Vec::new()
        };
        let icon_ms = if run_icons && self.has_icon_detect() {
            t_i.elapsed().as_millis() as u64
        } else {
            0
        };

        let t_o = Instant::now();
        let ocr_lines = if run_ocr && self.has_ocr() {
            self.recognize_text_raw(img).unwrap_or_default()
        } else {
            Vec::new()
        };
        let ocr_ms = if run_ocr && self.has_ocr() {
            t_o.elapsed().as_millis() as u64
        } else {
            0
        };

        self.cache = DirtyTileCache {
            width: img.width,
            height: img.height,
            hashes: new_hashes,
            valid: true,
            icons: icons.clone(),
            ocr_lines: ocr_lines.clone(),
        };

        VisionOutput {
            icons,
            ocr_lines,
            cache_hit: false,
            partial_roi: false,
            icon_ms,
            ocr_ms,
        }
    }

    // ------------------------------------------------------------------------
    // OmniParser v2 `icon_detect` YOLO ONNX (640x640 letterbox + NMS)
    // ------------------------------------------------------------------------
    fn detect_icons_raw(&mut self, img: &BgraImage) -> Result<Vec<DetectedIcon>, String> {
        let Some(session) = self.icon_session.as_mut() else {
            return Ok(Vec::new());
        };
        const INPUT_SIZE: usize = 640;
        let sw = img.width.max(1) as f32;
        let sh = img.height.max(1) as f32;
        let scale = (INPUT_SIZE as f32 / sw).min(INPUT_SIZE as f32 / sh);
        let new_w = ((sw * scale).round() as usize).clamp(1, INPUT_SIZE);
        let new_h = ((sh * scale).round() as usize).clamp(1, INPUT_SIZE);
        let pad_x = (INPUT_SIZE - new_w) / 2;
        let pad_y = (INPUT_SIZE - new_h) / 2;

        // Letterbox fill 114/255 (~0.447) in NCHW RGB [1, 3, 640, 640]
        let plane = INPUT_SIZE * INPUT_SIZE;
        let mut data = vec![114.0f32 / 255.0; 3 * plane];
        let src_w = img.width as usize;
        let src_h = img.height as usize;

        for dy in 0..new_h {
            let sy = ((dy as f32 / scale) as usize).min(src_h - 1);
            let src_row = sy * src_w;
            let dst_row = (pad_y + dy) * INPUT_SIZE + pad_x;
            for dx in 0..new_w {
                let sx = ((dx as f32 / scale) as usize).min(src_w - 1);
                let pidx = (src_row + sx) * 4;
                let dst = dst_row + dx;
                data[dst] = img.pixels[pidx + 2] as f32 / 255.0; // R
                data[plane + dst] = img.pixels[pidx + 1] as f32 / 255.0; // G
                data[2 * plane + dst] = img.pixels[pidx] as f32 / 255.0; // B
            }
        }

        let input = Tensor::from_array(([1usize, 3, INPUT_SIZE, INPUT_SIZE], data))
            .map_err(|e| format!("yolo tensor: {e}"))?;
        let outputs = session
            .run(ort::inputs![input])
            .map_err(|e| format!("yolo run: {e}"))?;
        let (shape, raw) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("yolo output: {e}"))?;

        let dims: Vec<usize> = shape.iter().map(|&d| d.max(0) as usize).collect();
        let mut boxes: Vec<DetectedIcon> = Vec::new();
        let conf_thresh = 0.18f32;
        let max_area = sw * sh * 0.85;

        let push_box = |boxes: &mut Vec<DetectedIcon>, x1: f32, y1: f32, x2: f32, y2: f32, conf: f32| {
            if conf < conf_thresh {
                return;
            }
            let fx1 = ((x1 - pad_x as f32) / scale).clamp(0.0, sw);
            let fy1 = ((y1 - pad_y as f32) / scale).clamp(0.0, sh);
            let fx2 = ((x2 - pad_x as f32) / scale).clamp(0.0, sw);
            let fy2 = ((y2 - pad_y as f32) / scale).clamp(0.0, sh);
            let bw = fx2 - fx1;
            let bh = fy2 - fy1;
            if bw >= 10.0 && bh >= 10.0 && (bw * bh) < max_area {
                boxes.push(DetectedIcon {
                    rect: [fx1.round() as i32, fy1.round() as i32, bw.round() as i32, bh.round() as i32],
                    confidence: conf,
                });
            }
        };

        if dims.len() == 3 && dims[1] >= 5 && dims[2] > dims[1] {
            // Standard Ultralytics/OmniParser v2 layout: [1, C(5+), N(8400)]
            let c = dims[1];
            let n = dims[2];
            for i in 0..n {
                let cx = raw[i];
                let cy = raw[n + i];
                let w = raw[2 * n + i];
                let h = raw[3 * n + i];
                let mut best_conf = 0.0f32;
                for ch in 4..c {
                    best_conf = best_conf.max(raw[ch * n + i]);
                }
                if best_conf >= conf_thresh {
                    push_box(&mut boxes, cx - w * 0.5, cy - h * 0.5, cx + w * 0.5, cy + h * 0.5, best_conf);
                }
            }
        } else if dims.len() == 3 && dims[2] >= 5 {
            // Transposed [1, N, C]
            let n = dims[1];
            let c = dims[2];
            for i in 0..n {
                let base = i * c;
                if c == 6 {
                    // Post-NMS [x1, y1, x2, y2, conf, cls]
                    push_box(&mut boxes, raw[base], raw[base + 1], raw[base + 2], raw[base + 3], raw[base + 4]);
                } else {
                    let cx = raw[base];
                    let cy = raw[base + 1];
                    let w = raw[base + 2];
                    let h = raw[base + 3];
                    let mut best_conf = 0.0f32;
                    for ch in 4..c {
                        best_conf = best_conf.max(raw[base + ch]);
                    }
                    push_box(&mut boxes, cx - w * 0.5, cy - h * 0.5, cx + w * 0.5, cy + h * 0.5, best_conf);
                }
            }
        }

        // NMS (IoU = 0.45)
        boxes.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        let mut kept: Vec<DetectedIcon> = Vec::with_capacity(boxes.len().min(90));
        for cand in boxes {
            if kept.iter().all(|k| rect_iou(k.rect, cand.rect) < 0.45) {
                kept.push(cand);
                if kept.len() >= 90 {
                    break;
                }
            }
        }
        Ok(kept)
    }

    // ------------------------------------------------------------------------
    // Official PP-OCRv5 Mobile ONNX (DBNet Det + Batched CTC Rec)
    // ------------------------------------------------------------------------
    fn recognize_text_raw(&mut self, img: &BgraImage) -> Result<Vec<OcrLine>, String> {
        if !self.has_ocr() {
            return Ok(Vec::new());
        }
        let det_boxes = self.run_ocr_det(img)?;
        if det_boxes.is_empty() {
            return Ok(Vec::new());
        }
        self.run_ocr_rec(img, &det_boxes)
    }

    fn run_ocr_det(&mut self, img: &BgraImage) -> Result<Vec<[i32; 4]>, String> {
        let Some(session) = self.ocr_det_session.as_mut() else {
            return Ok(Vec::new());
        };
        let sw = img.width.max(1) as f32;
        let sh = img.height.max(1) as f32;
        let max_side = 960.0f32;
        let ratio = if sw.max(sh) > max_side {
            max_side / sw.max(sh)
        } else {
            1.0
        };
        let rw = (((sw * ratio) / 32.0).round() as usize * 32).max(32);
        let rh = (((sh * ratio) / 32.0).round() as usize * 32).max(32);
        let scale_x = rw as f32 / sw;
        let scale_y = rh as f32 / sh;

        let mean = [0.485f32, 0.456f32, 0.406f32];
        let std = [0.229f32, 0.224f32, 0.225f32];
        let plane = rw * rh;
        let mut data = vec![0.0f32; 3 * plane];
        let src_w = img.width as usize;
        let src_h = img.height as usize;

        for dy in 0..rh {
            let sy = ((dy as f32 / scale_y) as usize).min(src_h - 1);
            let src_row = sy * src_w;
            let dst_row = dy * rw;
            for dx in 0..rw {
                let sx = ((dx as f32 / scale_x) as usize).min(src_w - 1);
                let pidx = (src_row + sx) * 4;
                let dst = dst_row + dx;
                // PaddleOCR DBNet expects BGR channel order with ImageNet mean/std
                let b = img.pixels[pidx] as f32 / 255.0;
                let g = img.pixels[pidx + 1] as f32 / 255.0;
                let r = img.pixels[pidx + 2] as f32 / 255.0;
                data[dst] = (b - mean[0]) / std[0];
                data[plane + dst] = (g - mean[1]) / std[1];
                data[2 * plane + dst] = (r - mean[2]) / std[2];
            }
        }

        let input = Tensor::from_array(([1usize, 3, rh, rw], data)).map_err(|e| format!("det tensor: {e}"))?;
        let outputs = session.run(ort::inputs![input]).map_err(|e| format!("det run: {e}"))?;
        let (shape, prob) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("det output: {e}"))?;

        let out_h = shape.get(2).copied().unwrap_or(rh as i64).max(1) as usize;
        let out_w = shape.get(3).copied().unwrap_or(rw as i64).max(1) as usize;
        let map_len = (out_h * out_w).min(prob.len());

        // Fast 4-connected BFS connected-components on probability map (> 0.30)
        let mut visited = vec![false; map_len];
        let mut queue = VecDeque::new();
        let mut raw_boxes: Vec<[i32; 4]> = Vec::new();
        let thresh = 0.30f32;

        for y in 0..out_h {
            for x in 0..out_w {
                let idx = y * out_w + x;
                if idx >= map_len || visited[idx] || prob[idx] <= thresh {
                    continue;
                }
                visited[idx] = true;
                queue.clear();
                queue.push_back((x, y));
                let mut min_x = x;
                let mut max_x = x;
                let mut min_y = y;
                let mut max_y = y;
                let mut count = 0usize;
                let mut sum_prob = 0.0f32;

                while let Some((cx, cy)) = queue.pop_front() {
                    let ci = cy * out_w + cx;
                    count += 1;
                    sum_prob += prob[ci];
                    min_x = min_x.min(cx);
                    max_x = max_x.max(cx);
                    min_y = min_y.min(cy);
                    max_y = max_y.max(cy);

                    let nbrs = [
                        (cx.wrapping_sub(1), cy),
                        (cx + 1, cy),
                        (cx, cy.wrapping_sub(1)),
                        (cx, cy + 1),
                    ];
                    for (nx, ny) in nbrs {
                        if nx < out_w && ny < out_h {
                            let ni = ny * out_w + nx;
                            if ni < map_len && !visited[ni] && prob[ni] > thresh {
                                visited[ni] = true;
                                queue.push_back((nx, ny));
                            }
                        }
                    }
                }

                if count < 8 || (sum_prob / count as f32) < 0.48 {
                    continue;
                }
                let bw = (max_x - min_x + 1) as f32;
                let bh = (max_y - min_y + 1) as f32;
                if bw < 6.0 || bh < 4.0 {
                    continue;
                }

                // DBNet unclip expansion (~35% height vertically, ~45% height horizontally) and map back to frame coords
                let pad_h = (bh * 0.35).clamp(2.5, 10.0);
                let pad_w = (bh * 0.45).clamp(3.0, 12.0);
                let fx0 = ((min_x as f32 - pad_w) / scale_x).clamp(0.0, sw - 1.0);
                let fy0 = ((min_y as f32 - pad_h) / scale_y).clamp(0.0, sh - 1.0);
                let fx1 = ((max_x as f32 + 1.0 + pad_w) / scale_x).clamp(fx0 + 1.0, sw);
                let fy1 = ((max_y as f32 + 1.0 + pad_h) / scale_y).clamp(fy0 + 1.0, sh);
                raw_boxes.push([
                    fx0.round() as i32,
                    fy0.round() as i32,
                    (fx1 - fx0).round() as i32,
                    (fy1 - fy0).round() as i32,
                ]);
            }
        }

        // Merge horizontally adjacent word/character fragments on the same text line
        raw_boxes.sort_by_key(|r| (r[1] / 10, r[0]));
        let mut merged: Vec<[i32; 4]> = Vec::with_capacity(raw_boxes.len());
        for b in raw_boxes {
            if let Some(prev) = merged.last_mut() {
                let y_overlap = (prev[1] + prev[3]).min(b[1] + b[3]) - prev[1].max(b[1]);
                let min_h = prev[3].min(b[3]).max(1);
                let x_gap = b[0] - (prev[0] + prev[2]);
                if y_overlap * 2 >= min_h && x_gap >= -4 && x_gap <= (min_h as f32 * 1.1) as i32 {
                    let nx0 = prev[0].min(b[0]);
                    let ny0 = prev[1].min(b[1]);
                    let nx1 = (prev[0] + prev[2]).max(b[0] + b[2]);
                    let ny1 = (prev[1] + prev[3]).max(b[1] + b[3]);
                    *prev = [nx0, ny0, nx1 - nx0, ny1 - ny0];
                    continue;
                }
            }
            merged.push(b);
        }

        merged.truncate(48);
        Ok(merged)
    }

    fn run_ocr_rec(&mut self, img: &BgraImage, boxes: &[[i32; 4]]) -> Result<Vec<OcrLine>, String> {
        let Some(session) = self.ocr_rec_session.as_mut() else {
            return Ok(Vec::new());
        };
        const REC_H: usize = 48;
        const BATCH_SIZE: usize = 8;
        let mut results: Vec<OcrLine> = Vec::with_capacity(boxes.len());
        let src_w = img.width as usize;
        let src_h = img.height as usize;

        // Sort crops by aspect ratio before batching so short labels don't get padded to 480px!
        let mut indexed: Vec<(usize, [i32; 4], usize)> = boxes
            .iter()
            .enumerate()
            .map(|(i, &r)| {
                let ratio = (r[2].max(1) as f32) / (r[3].max(1) as f32);
                let tw = ((REC_H as f32 * ratio).ceil() as usize).clamp(16, 480);
                (i, r, tw)
            })
            .collect();
        indexed.sort_by_key(|x| x.2);

        let mut ordered_results: Vec<(usize, OcrLine)> = Vec::with_capacity(boxes.len());

        for chunk in indexed.chunks(BATCH_SIZE) {
            let max_w = chunk.iter().map(|x| x.2).max().unwrap_or(64).max(32);
            let batch_w = ((max_w + 31) / 32) * 32;
            let b = chunk.len();
            let plane = REC_H * batch_w;
            let mut data = vec![0.0f32; b * 3 * plane];

            for (bi, &(_, rect, tw_raw)) in chunk.iter().enumerate() {
                let tw = tw_raw.min(batch_w);
                let x0 = rect[0].clamp(0, img.width as i32 - 1) as f32;
                let y0 = rect[1].clamp(0, img.height as i32 - 1) as f32;
                let rw = (rect[2].max(1) as f32).min(src_w as f32 - x0);
                let rh = (rect[3].max(1) as f32).min(src_h as f32 - y0);
                let base_off = bi * 3 * plane;

                // Bilinear resize + BGR normalization [-1, 1] for crisp small-font UI text
                for dy in 0..REC_H {
                    let sy_f = y0 + (dy as f32 + 0.5) * (rh / REC_H as f32) - 0.5;
                    let sy0 = (sy_f.floor() as isize).clamp(0, src_h as isize - 1) as usize;
                    let sy1 = (sy0 + 1).min(src_h - 1);
                    let wy = (sy_f - sy0 as f32).clamp(0.0, 1.0);
                    let wy0 = 1.0 - wy;
                    let dst_row = dy * batch_w;

                    for dx in 0..tw {
                        let sx_f = x0 + (dx as f32 + 0.5) * (rw / tw as f32) - 0.5;
                        let sx0 = (sx_f.floor() as isize).clamp(0, src_w as isize - 1) as usize;
                        let sx1 = (sx0 + 1).min(src_w - 1);
                        let wx = (sx_f - sx0 as f32).clamp(0.0, 1.0);
                        let wx0 = 1.0 - wx;

                        let p00 = (sy0 * src_w + sx0) * 4;
                        let p01 = (sy0 * src_w + sx1) * 4;
                        let p10 = (sy1 * src_w + sx0) * 4;
                        let p11 = (sy1 * src_w + sx1) * 4;

                        let interp = |c: usize| -> f32 {
                            let top = img.pixels[p00 + c] as f32 * wx0 + img.pixels[p01 + c] as f32 * wx;
                            let bot = img.pixels[p10 + c] as f32 * wx0 + img.pixels[p11 + c] as f32 * wx;
                            ((top * wy0 + bot * wy) / 255.0 - 0.5) * 2.0
                        };

                        let dst = dst_row + dx;
                        data[base_off + dst] = interp(0); // B
                        data[base_off + plane + dst] = interp(1); // G
                        data[base_off + 2 * plane + dst] = interp(2); // R
                    }
                }
            }

            let input = Tensor::from_array(([b, 3, REC_H, batch_w], data))
                .map_err(|e| format!("rec tensor: {e}"))?;
            let outputs = session.run(ort::inputs![input]).map_err(|e| format!("rec run: {e}"))?;
            let (shape, logits) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("rec output: {e}"))?;

            let steps = shape.get(1).copied().unwrap_or(0).max(0) as usize;
            let classes = shape.get(2).copied().unwrap_or(0).max(0) as usize;
            if steps == 0 || classes == 0 {
                continue;
            }

            for (bi, &(orig_idx, rect, _)) in chunk.iter().enumerate() {
                let mut text = String::new();
                let mut prev_idx = 0usize;
                let mut conf_sum = 0.0f32;
                let mut conf_cnt = 0usize;

                for t in 0..steps {
                    let off = (bi * steps + t) * classes;
                    if off + classes > logits.len() {
                        break;
                    }
                    let slice = &logits[off..off + classes];
                    let mut best_i = 0usize;
                    let mut best_v = f32::NEG_INFINITY;
                    for (ci, &v) in slice.iter().enumerate() {
                        if v > best_v {
                            best_v = v;
                            best_i = ci;
                        }
                    }
                    if best_i > 0 && best_i != prev_idx {
                        let dict_i = best_i - 1;
                        if let Some(tok) = self.dict.get(dict_i) {
                            text.push_str(tok);
                        } else if dict_i == self.dict.len() {
                            text.push(' ');
                        }
                        conf_sum += best_v;
                        conf_cnt += 1;
                    }
                    prev_idx = best_i;
                }

                let trimmed = text.trim().to_string();
                let avg_conf = if conf_cnt > 0 { conf_sum / conf_cnt as f32 } else { 0.0 };
                if !trimmed.is_empty() && avg_conf >= 0.45 {
                    ordered_results.push((orig_idx, OcrLine { text: trimmed, rect }));
                }
            }
        }

        ordered_results.sort_by_key(|x| x.0);
        results.extend(ordered_results.into_iter().map(|x| x.1));
        Ok(results)
    }
}

/// Fuse OmniParser v2 YOLO icon boxes + PP-OCRv5 text into the `UiElement` list so every
/// interactive widget (including Xiaohongshu's trending-placeholder search bar & unlabelled icons)
/// receives a first-class `#id` SoM box and semantic text label!
pub fn fuse_icons_into_elements(
    elements: &mut Vec<UiElement>,
    icons: &[DetectedIcon],
    ocr_lines: &[OcrLine],
    region: [i32; 4],
    frame_size: [u32; 2],
) {
    if icons.is_empty() {
        return;
    }
    let sx = region[2].max(1) as f32 / frame_size[0].max(1) as f32;
    let sy = region[3].max(1) as f32 / frame_size[1].max(1) as f32;
    let mut next_id = elements.iter().map(|e| e.id).max().unwrap_or(0) + 1;

    for ic in icons {
        // Skip if already represented by a UIA element with strong overlap
        if elements.iter().any(|e| rect_iou(e.rect, ic.rect) >= 0.45) {
            continue;
        }
        // Attach any OCR text inside this YOLO box (e.g. "+ 谢谢电影2026" inside search bar pill!)
        let mut texts: Vec<&str> = Vec::new();
        for line in ocr_lines {
            if rect_overlap_ratio(line.rect, ic.rect) >= 0.45 {
                texts.push(line.text.as_str());
            }
        }
        let label = texts.join(" ");
        let control_type = if ic.rect[2] >= 110 && ic.rect[3] <= 56 && ic.rect[2] >= ic.rect[3] * 3 {
            // Wide horizontal pill/bar (like search bar or input field)
            "vision_input"
        } else if label.is_empty() {
            "vision_icon"
        } else {
            "vision_control"
        };

        let screen_rect = [
            region[0] + (ic.rect[0] as f32 * sx).round() as i32,
            region[1] + (ic.rect[1] as f32 * sy).round() as i32,
            (ic.rect[2] as f32 * sx).round() as i32,
            (ic.rect[3] as f32 * sy).round() as i32,
        ];

        elements.push(UiElement {
            id: next_id,
            control_type: control_type.to_string(),
            name: label,
            automation_id: format!("yolo:{:.2}", ic.confidence),
            value: None,
            enabled: true,
            rect: ic.rect,
            screen_rect,
        });
        next_id += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_tile_hashes_detect_local_change() {
        let mut img = BgraImage {
            width: 320,
            height: 160,
            pixels: vec![0x80; 320 * 160 * 4],
        };
        let h1 = compute_tile_hashes(&img);
        let h2 = compute_tile_hashes(&img);
        assert_eq!(h1, h2);

        // Mutate top-left tile only
        for y in 4..20 {
            for x in 4..20 {
                let i = (y * 320 + x) * 4;
                img.pixels[i] = 0x10;
                img.pixels[i + 1] = 0xEE;
            }
        }
        let h3 = compute_tile_hashes(&img);
        let diff_cnt = (0..TILE_COUNT).filter(|&i| h1[i] != h3[i]).count();
        assert_eq!(diff_cnt, 1);
    }

    #[test]
    fn fuses_yolo_search_bar_with_ocr_placeholder() {
        let mut els = Vec::new();
        let icons = vec![DetectedIcon {
            rect: [260, 42, 420, 38],
            confidence: 0.88,
        }];
        let ocr = vec![OcrLine {
            text: "谢谢电影2026".into(),
            rect: [290, 50, 120, 22],
        }];
        fuse_icons_into_elements(&mut els, &icons, &ocr, [0, 0, 1920, 1080], [960, 540]);
        assert_eq!(els.len(), 1);
        assert_eq!(els[0].control_type, "vision_input");
        assert_eq!(els[0].name, "谢谢电影2026");
        assert_eq!(els[0].id, 1);
    }
}
