//! Offline Reproducible Simulated-App Regression Harness (inspired by Freefall's `BENCHMARKS.md` + simulated client).
//!
//! Runs end-to-end desktop agent scenarios completely offline (0 network, 0 LLM cost, 0 real mouse/keyboard)
//! so every change to streaming DSL, StreamGuard, stale_target, attention compression, and routing can be
//! verified deterministically in milliseconds via `cargo test --workspace`.

use crate::types::Action;

#[derive(Debug, Default)]
pub struct SimulatedBrowserApp {
    pub url: String,
    pub search_box_focused: bool,
    pub search_query: String,
    pub submitted_query: Option<String>,
    pub executed_count: usize,
}

impl SimulatedBrowserApp {
    /// Apply one `Action` against the simulated Xiaohongshu-style SPA page (`960x540` frame).
    pub fn apply(&mut self, action: &Action) -> Result<String, String> {
        self.executed_count += 1;
        match action {
            Action::OpenUrl { url, .. } => {
                self.url = url.clone();
                Ok(format!("opened {url}"))
            }
            Action::Click { x, y, .. } => {
                // Search bar pill rect = [260, 42, 420, 38] -> x in 260..680, y in 42..80
                if *x >= 260.0 && *x <= 680.0 && *y >= 42.0 && *y <= 80.0 {
                    self.search_box_focused = true;
                    Ok("focused search box".into())
                } else {
                    self.search_box_focused = false;
                    Ok(format!("clicked ({x},{y}) outside search box"))
                }
            }
            Action::Type { text } | Action::Paste { text } => {
                if !self.search_box_focused {
                    return Err("search box not focused".into());
                }
                self.search_query.push_str(text);
                Ok(format!("typed {text}"))
            }
            Action::Press { keys } => {
                if keys.eq_ignore_ascii_case("enter") && self.search_box_focused {
                    self.submitted_query = Some(self.search_query.clone());
                    self.url = format!("https://www.xiaohongshu.com/search_result?keyword={}", self.search_query);
                    Ok(format!("submitted search: {}", self.search_query))
                } else {
                    Ok(format!("pressed {keys}"))
                }
            }
            Action::Wait { .. } | Action::ObserveScreen { .. } => Ok("ok".into()),
            other => Ok(format!("simulated {other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attention;
    use crate::command_dsl::{LineStreamParser, ParsedLine, StreamGuard};
    use crate::instant;
    use crate::types::{OcrLine, UiElement};
    #[cfg(windows)]
    use crate::ax::check_stale_snapshot;
    #[cfg(windows)]
    use crate::vision_onnx::{DetectedIcon, fuse_icons_into_elements};

    #[test]
    fn sim_xiaohongshu_trending_placeholder_streaming_e2e() {
        let mut app = SimulatedBrowserApp::default();

        // Turn 1: Streamed DSL opens Xiaohongshu and requests observe
        let mut p1 = LineStreamParser::new();
        let chunks1 = [
            "thought \"打开小红书并观察页面\"\nopen_url ",
            "\"https://www.xiaohongshu.com/explore\" \"chrome\"\nwait 2000\nobserve\n",
        ];
        for c in chunks1 {
            for item in p1.feed(c) {
                if let ParsedLine::Action(a) = item {
                    app.apply(&a).unwrap();
                }
            }
        }
        assert_eq!(app.url, "https://www.xiaohongshu.com/explore");

        // Vision fusion: OmniParser YOLO detects search bar pill + PP-OCRv5 reads "+ 谢谢电影2026"
        let mut elements: Vec<UiElement> = Vec::new();
        let ocr = vec![OcrLine {
            text: "+ 谢谢电影2026".into(),
            rect: [290, 50, 140, 22],
        }];
        #[cfg(windows)]
        {
            let icons = vec![DetectedIcon {
                rect: [260, 42, 420, 38],
                confidence: 0.91,
            }];
            fuse_icons_into_elements(&mut elements, &icons, &ocr, [0, 0, 1920, 1080], [960, 540]);
            assert_eq!(elements[0].control_type, "vision_input");
            assert_eq!(elements[0].name, "+ 谢谢电影2026");
        }
        let comp = attention::compress_screen(&elements, &ocr, 960, 540, &["搜索".into(), "stepfun".into()], None);
        assert!(comp.text.contains("谢谢电影2026"));

        // Turn 2: Streamed macro batch clicks search bar center (470, 61), types "stepfun", presses enter
        let mut p2 = LineStreamParser::new();
        let turn2_stream = [
            "thought \"点击顶部搜索框输入 stepfun\"\n",
            "click 470 61\n",
            "type \"stepfun\"\n",
            "press enter\n",
        ];
        for c in turn2_stream {
            for item in p2.feed(c) {
                if let ParsedLine::Action(a) = item {
                    app.apply(&a).unwrap();
                }
            }
        }
        assert_eq!(app.submitted_query.as_deref(), Some("stepfun"));
        assert!(app.url.contains("keyword=stepfun"));

        // Turn 3: Streamed multiline Markdown deliverable after `done`
        let mut p3 = LineStreamParser::new();
        p3.feed("done\n### 小红书 StepFun 帖子标题\n- 1. Step 5 实测体验\n- 2. 阶跃星辰开源模型上手\n");
        let (_, done_md) = p3.finish();
        let report = done_md.expect("deliverable markdown");
        assert!(report.contains("Step 5 实测体验"));
    }

    #[cfg(windows)]
    #[test]
    fn sim_stale_target_refuses_shifted_or_renamed_element() {
        // Exact match -> OK
        assert!(check_stale_snapshot("提交", 50000, [100, 100, 80, 32], "提交", 50000, [104, 102, 80, 32], true, false).is_ok());
        // Name changed ("提交" -> "删除全部") -> REFUSED!
        let err1 = check_stale_snapshot("提交", 50000, [100, 100, 80, 32], "删除全部", 50000, [100, 100, 80, 32], true, false).unwrap_err();
        assert!(err1.contains("stale_target"));
        // Element moved by 120px -> REFUSED!
        let err2 = check_stale_snapshot("提交", 50000, [100, 100, 80, 32], "提交", 50000, [240, 100, 80, 32], true, false).unwrap_err();
        assert!(err2.contains("stale_target"));
        // Became password field -> REFUSED!
        let err3 = check_stale_snapshot("输入", 50004, [100, 100, 200, 32], "输入", 50004, [100, 100, 200, 32], true, true).unwrap_err();
        assert!(err3.contains("stale_target"));
    }

    #[test]
    fn sim_stream_guard_prevents_double_click_on_reconnect() {
        let mut g = StreamGuard::new();
        assert_eq!(g.feed_indexed(0, 0, "click 470 61\n"), "click 470 61\n");
        // Replayed chunk from transport retry -> ignored!
        assert_eq!(g.feed_indexed(0, 0, "click 470 61\n"), "");
        // Attempt 1 agrees with prefix then continues
        assert_eq!(g.feed_indexed(1, 0, "click 470 61\ntype \"stepfun\"\n"), "type \"stepfun\"\n");
        // Attempt 2 tries to change already-executed click -> diverged!
        assert_eq!(g.feed_indexed(2, 0, "click 10 10\n"), "");
        assert!(g.diverged.is_some());
    }

    #[test]
    fn sim_multi_hop_research_dsl_and_instant_guard() {
        // Compound task must NOT be hijacked by 0-LLM instant fast-path
        assert!(instant::match_instant("直接打开浏览器搜索minimax并且告诉我他们最近发了什么").is_none());
        assert!(instant::match_instant("帮我打开微信").is_some());

        // Multi-hop DSL parsing produces exact WebSearch + WebFetch actions
        let mut p = LineStreamParser::new();
        let items = p.feed(
            "thought \"先查 Step 5 在 AA 榜单分数\"\nweb_search \"Step 5 Artificial Analysis score\"\nweb_fetch \"https://artificialanalysis.ai/models/step-5\"\n",
        );
        assert_eq!(items.len(), 3);
        assert!(matches!(items[1], ParsedLine::Action(Action::WebSearch { .. })));
        assert!(matches!(items[2], ParsedLine::Action(Action::WebFetch { .. })));
    }
}
