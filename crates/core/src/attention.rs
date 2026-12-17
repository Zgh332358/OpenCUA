//! Task-Conditioned 3-Level Attention Entropy Compression Engine (Scheme 5).
//!
//! Replaces 2,000+ visual tokens of redundant full-screen pixels with a ~150–350 token
//! spatial layout representation:
//! - Tier 1 (Lossless, score >= 0.55): full text, exact [x,y,w,h], value, [NEW] temporal override.
//! - Tier 2 (Spatial Skeleton, 0.25..0.55): compact zone-grouped anchors preventing coordinate drift.
//! - Tier 3 (Pruned, < 0.25): collapsed into a 1-line summary with `inspect_region` escape hatch.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::types::{OcrLine, UiElement};

/// Lightweight fingerprint of the previous frame used for temporal-delta override.
#[derive(Debug, Clone, Default)]
pub struct ScreenSnapshot {
    signatures: HashSet<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AttentionStats {
    pub total_items: usize,
    pub tier1_lossless: usize,
    pub tier2_skeleton: usize,
    pub tier3_pruned: usize,
    pub new_delta_items: usize,
    /// Estimated equivalent tokens for a raw 1280p VLM image + raw JSON table.
    pub raw_est_tokens: usize,
    /// Estimated tokens of the compressed spatial text representation.
    pub compressed_est_tokens: usize,
    pub compression_pct: u8,
}

#[derive(Debug, Clone)]
pub struct CompressedScreen {
    pub text: String,
    pub stats: AttentionStats,
    pub snapshot: ScreenSnapshot,
}

#[derive(Clone)]
struct PerceptItem {
    id: Option<usize>, // Some(#N) for UIA, None for OCR-only
    kind: String,
    label: String,
    value: Option<String>,
    rect: [i32; 4],
    is_new: bool,
    score: f32,
    zone: &'static str,
}

fn spatial_zone(rect: [i32; 4], width: u32, height: u32) -> &'static str {
    let fw = width.max(1) as f32;
    let fh = height.max(1) as f32;
    let cx = (rect[0] as f32 + rect[2] as f32 * 0.5) / fw;
    let cy = (rect[1] as f32 + rect[3] as f32 * 0.5) / fh;

    if cy < 0.13 {
        "@TOP_BAR"
    } else if cy > 0.88 {
        "@BOTTOM_BAR"
    } else if cx < 0.22 {
        "@LEFT_NAV"
    } else if cx > 0.78 {
        "@RIGHT_PANEL"
    } else {
        "@MAIN_AREA"
    }
}

fn item_signature(kind: &str, label: &str, rect: [i32; 4]) -> String {
    // Quantize position to 24px grid so 1-2px animation jitter does not look like a brand-new element.
    let gx = rect[0] / 24;
    let gy = rect[1] / 24;
    let short: String = label.chars().take(48).collect();
    format!("{kind}|{short}|{gx},{gy}")
}

fn is_interactive_type(t: &str) -> bool {
    matches!(
        t,
        "button"
            | "edit"
            | "link"
            | "checkbox"
            | "radio"
            | "combobox"
            | "menuitem"
            | "tabitem"
            | "listitem"
            | "treeitem"
            | "slider"
            | "vision_input"
            | "vision_control"
            | "vision_icon"
    )
}

fn rect_overlaps_strongly(a: [i32; 4], b: [i32; 4]) -> bool {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    if x2 <= x1 || y2 <= y1 {
        return false;
    }
    let inter = (x2 - x1) as f64 * (y2 - y1) as f64;
    let area_a = (a[2].max(1) as f64) * (a[3].max(1) as f64);
    inter / area_a > 0.65
}

fn matches_hints(haystack_lower: &str, hints_lower: &[String]) -> bool {
    if haystack_lower.is_empty() {
        return false;
    }
    hints_lower
        .iter()
        .any(|h| !h.is_empty() && haystack_lower.contains(h.as_str()))
}

/// Fuse UIA + OCR into a 3-level task-conditioned attention-compressed spatial representation.
pub fn compress_screen(
    elements: &[UiElement],
    ocr_lines: &[OcrLine],
    width: u32,
    height: u32,
    attention_hints: &[String],
    prev: Option<&ScreenSnapshot>,
) -> CompressedScreen {
    let hints_lower: Vec<String> = attention_hints
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect();

    let mut items: Vec<PerceptItem> = Vec::with_capacity(elements.len() + ocr_lines.len());
    let mut new_sigs = HashSet::new();

    // 1) Ingest UIA elements
    for el in elements {
        let label = if !el.name.is_empty() {
            el.name.clone()
        } else {
            el.automation_id.clone()
        };
        if label.trim().is_empty() && el.value.is_none() && !is_interactive_type(&el.control_type) {
            continue;
        }
        let sig = item_signature(&el.control_type, &label, el.rect);
        let is_new = prev.is_some_and(|p| !p.signatures.contains(&sig));
        new_sigs.insert(sig);

        let interactive = is_interactive_type(&el.control_type);
        let hay = format!(
            "{} {} {}",
            label,
            el.control_type,
            el.value.as_deref().unwrap_or("")
        )
        .to_ascii_lowercase();

        let mut score: f32 = 0.08;
        if interactive {
            score += 0.26;
        }
        if matches_hints(&hay, &hints_lower) {
            score += 0.48;
        }
        // Temporal Change Override (时序变化一票否决): newly appeared popups/results/toasts -> forced Tier 1!
        if is_new {
            score += 0.62;
        }
        let zone = spatial_zone(el.rect, width, height);
        if zone == "@MAIN_AREA" {
            score += 0.08;
        }

        items.push(PerceptItem {
            id: Some(el.id),
            kind: el.control_type.clone(),
            label,
            value: el.value.clone(),
            rect: el.rect,
            is_new,
            score: score.min(1.0),
            zone,
        });
    }

    // 2) Ingest OCR lines (deduplicating lines already covered by a UIA element)
    for line in ocr_lines {
        let text = line.text.trim();
        if text.is_empty() {
            continue;
        }
        let duplicated = elements
            .iter()
            .any(|el| rect_overlaps_strongly(line.rect, el.rect) && el.name.contains(text));
        if duplicated {
            continue;
        }
        let sig = item_signature("ocr", text, line.rect);
        let is_new = prev.is_some_and(|p| !p.signatures.contains(&sig));
        new_sigs.insert(sig);

        let hay = text.to_ascii_lowercase();
        let mut score: f32 = 0.14;
        if matches_hints(&hay, &hints_lower) {
            score += 0.48;
        }
        if is_new {
            score += 0.62;
        }
        let zone = spatial_zone(line.rect, width, height);
        if zone == "@MAIN_AREA" {
            score += 0.14;
        }
        // Long readable content in main area is valuable when reading/summarizing
        if text.chars().count() >= 12 && zone == "@MAIN_AREA" {
            score += 0.16;
        }

        items.push(PerceptItem {
            id: None,
            kind: "ocr".into(),
            label: text.to_string(),
            value: None,
            rect: line.rect,
            is_new,
            score: score.min(1.0),
            zone,
        });
    }

    // Sort top-to-bottom, left-to-right inside zones for natural reading order
    items.sort_by_key(|it| (it.rect[1] / 14, it.rect[0]));

    let mut tier1_cnt = 0usize;
    let mut tier2_cnt = 0usize;
    let mut tier3_cnt = 0usize;
    let mut new_delta_cnt = 0usize;

    let mut out = String::new();
    let zones = ["@TOP_BAR", "@LEFT_NAV", "@MAIN_AREA", "@RIGHT_PANEL", "@BOTTOM_BAR"];

    for z in zones {
        let mut zone_lines = Vec::new();
        for it in items.iter().filter(|x| x.zone == z) {
            if it.is_new {
                new_delta_cnt += 1;
            }
            if it.score >= 0.55 && tier1_cnt < 45 {
                // Tier 1: Lossless full detail
                tier1_cnt += 1;
                let id_tag = it.id.map(|i| format!("#{i} ")).unwrap_or_default();
                let new_tag = if it.is_new { " [NEW]" } else { "" };
                let val_tag = it
                    .value
                    .as_deref()
                    .map(|v| format!(" val={v:?}"))
                    .unwrap_or_default();
                zone_lines.push(format!(
                    "  * {id_tag}{} {:?} [{},{},{},{}]{val_tag}{new_tag}",
                    it.kind, it.label, it.rect[0], it.rect[1], it.rect[2], it.rect[3]
                ));
            } else if it.score >= 0.25 && tier2_cnt < 40 {
                // Tier 2: Compact spatial skeleton anchor (preserves topology, trims verbosity)
                tier2_cnt += 1;
                let id_tag = it.id.map(|i| format!("#{i} ")).unwrap_or_default();
                let short: String = it.label.chars().take(28).collect();
                let cx = it.rect[0] + it.rect[2] / 2;
                let cy = it.rect[1] + it.rect[3] / 2;
                zone_lines.push(format!("  - {id_tag}{} {:?} ({cx},{cy})", it.kind, short));
            } else {
                // Tier 3: Pruned low-saliency static noise
                tier3_cnt += 1;
            }
        }

        if !zone_lines.is_empty() {
            out.push_str(z);
            out.push('\n');
            for l in zone_lines {
                out.push_str(&l);
                out.push('\n');
            }
        }
    }

    if tier3_cnt > 0 {
        out.push_str(&format!(
            "[Tier3 减熵折叠: 已省略 {tier3_cnt} 个低相关性静态元素；若需查看盲区细节请调用 inspect_region]\n"
        ));
    }

    // Rough token estimation: 1280x720 ViT image (~1600 tokens) + raw JSON elements vs compressed text (~2.5 chars/token mixed CN/EN)
    let raw_est_tokens = 1600 + items.len() * 22;
    let compressed_est_tokens = (out.chars().count() / 2).max(20);
    let compression_pct = if raw_est_tokens > compressed_est_tokens {
        (((raw_est_tokens - compressed_est_tokens) * 100) / raw_est_tokens).min(99) as u8
    } else {
        0
    };

    CompressedScreen {
        text: out,
        stats: AttentionStats {
            total_items: items.len(),
            tier1_lossless: tier1_cnt,
            tier2_skeleton: tier2_cnt,
            tier3_pruned: tier3_cnt,
            new_delta_items: new_delta_cnt,
            raw_est_tokens,
            compressed_est_tokens,
            compression_pct,
        },
        snapshot: ScreenSnapshot { signatures: new_sigs },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_compression_tiers_and_temporal_delta() {
        let mut elements = Vec::new();
        for i in 1..=30 {
            let r = [20, i as i32 * 20, 120, 18];
            elements.push(UiElement {
                id: i,
                name: if i == 5 { "搜索 MiniMax".into() } else { format!("静态菜单项 {i}") },
                control_type: if i == 5 { "edit".into() } else { "text".into() },
                automation_id: String::new(),
                enabled: true,
                rect: r,
                screen_rect: r,
                value: None,
            });
        }
        let first = compress_screen(&elements, &[], 1280, 720, &["MiniMax".into()], None);
        assert!(first.stats.tier1_lossless >= 1);
        assert!(first.stats.compression_pct > 50);
        assert!(first.text.contains("搜索 MiniMax"));

        // Second frame adds a new popup notification -> temporal delta forces Tier 1 with [NEW]
        let mut elements2 = elements.clone();
        let r_pop = [500, 300, 200, 40];
        elements2.push(UiElement {
            id: 99,
            name: "确认发布弹窗".into(),
            control_type: "text".into(),
            automation_id: String::new(),
            enabled: true,
            rect: r_pop,
            screen_rect: r_pop,
            value: None,
        });
        let second = compress_screen(
            &elements2,
            &[],
            1280,
            720,
            &["MiniMax".into()],
            Some(&first.snapshot),
        );
        assert_eq!(second.stats.new_delta_items, 1);
        assert!(second.text.contains("[NEW]"));
        assert!(second.text.contains("确认发布弹窗"));
    }
}
