//! Shared cognitive working memory (`TaskNotebook`) for long-horizon Computer-Use tasks.
//!
//! Zero OS dependencies — shared identically by both:
//! - Desktop App (`win-cua-desktop`): prevents 8-step sliding-window amnesia & goal drift via
//!   pinned checklist anchors, lossless notes, and 1-line trajectory summaries for earlier steps.
//! - Step Code Plugin (`win-cua-server --mcp`): protects collected facts against host context
//!   compaction via `cua_notebook` MCP tool and renders live progress in the right-pane console.

use serde::{Deserialize, Serialize};

const MAX_CHECKLIST_ITEMS: usize = 30;
const MAX_NOTES: usize = 80;
const MAX_STEP_SUMMARIES: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub id: usize,
    pub title: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteEntry {
    pub id: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskNotebook {
    pub goal: String,
    pub checklist: Vec<ChecklistItem>,
    pub notes: Vec<NoteEntry>,
    pub step_summaries: Vec<String>,
}

impl TaskNotebook {
    pub fn new(goal: impl Into<String>) -> Self {
        Self {
            goal: goal.into(),
            checklist: Vec::new(),
            notes: Vec::new(),
            step_summaries: Vec::new(),
        }
    }

    pub fn reset(&mut self, goal: impl Into<String>) {
        self.goal = goal.into();
        self.checklist.clear();
        self.notes.clear();
        self.step_summaries.clear();
    }

    /// Replace the checklist with a fresh ordered set of task milestones.
    pub fn set_plan<I, S>(&mut self, items: I) -> usize
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.checklist.clear();
        for raw in items {
            let title = raw.into().trim().to_string();
            if title.is_empty() {
                continue;
            }
            if self.checklist.len() >= MAX_CHECKLIST_ITEMS {
                break;
            }
            let id = self.checklist.len() + 1;
            self.checklist.push(ChecklistItem {
                id,
                title,
                done: false,
            });
        }
        self.checklist.len()
    }

    /// Append one item to the checklist if not already full.
    pub fn add_checklist_item(&mut self, title: impl Into<String>) -> Option<usize> {
        let clean = title.into().trim().to_string();
        if clean.is_empty() || self.checklist.len() >= MAX_CHECKLIST_ITEMS {
            return None;
        }
        let id = self.checklist.len() + 1;
        self.checklist.push(ChecklistItem {
            id,
            title: clean,
            done: false,
        });
        Some(id)
    }

    /// Mark checklist item `id` (1-based) done or undone. Returns `true` if found.
    pub fn set_checked(&mut self, id: usize, done: bool) -> bool {
        if let Some(item) = self.checklist.iter_mut().find(|c| c.id == id) {
            item.done = done;
            true
        } else {
            false
        }
    }

    /// Append a lossless working note (deduplicates exact consecutive duplicates).
    pub fn add_note(&mut self, step: Option<usize>, text: impl Into<String>) -> Option<usize> {
        let clean = text.into().trim().to_string();
        if clean.is_empty() {
            return None;
        }
        if let Some(last) = self.notes.last() {
            if last.text == clean {
                return Some(last.id);
            }
        }
        if self.notes.len() >= MAX_NOTES {
            self.notes.remove(0);
        }
        let id = self.notes.last().map(|n| n.id + 1).unwrap_or(1);
        self.notes.push(NoteEntry { id, step, text: clean });
        Some(id)
    }

    /// Record a compact 1-line summary for one completed step (used to retain trajectory beyond the full sliding window).
    pub fn add_step_summary(&mut self, summary: impl Into<String>) {
        let clean = summary.into().trim().to_string();
        if clean.is_empty() {
            return;
        }
        if self.step_summaries.len() >= MAX_STEP_SUMMARIES {
            self.step_summaries.remove(0);
        }
        self.step_summaries.push(clean);
    }

    pub fn completion_stats(&self) -> (usize, usize) {
        let done = self.checklist.iter().filter(|c| c.done).count();
        (done, self.checklist.len())
    }

    /// Build the permanent pinned prompt block:
    /// 1) Task Checklist (completion anchor)
    /// 2) Lossless Working Notes (never evicted)
    /// 3) 1-line trajectory summaries for steps older than `recent_full_window`
    pub fn format_prompt_anchor(&self, recent_full_window: usize) -> String {
        let mut out = String::new();

        if !self.checklist.is_empty() {
            let (done, total) = self.completion_stats();
            out.push_str(&format!("\n[TASK CHECKLIST — COMPLETION ANCHOR ({done}/{total} done)]:\n"));
            for item in &self.checklist {
                let mark = if item.done { "x" } else { " " };
                out.push_str(&format!("  [{mark}] {}. {}\n", item.id, item.title));
            }
        }

        if !self.notes.is_empty() {
            out.push_str(&format!(
                "\n[PERSISTENT WORKING NOTES — NEVER EVICTED ({} entries)]:\n",
                self.notes.len()
            ));
            for n in &self.notes {
                if let Some(s) = n.step {
                    out.push_str(&format!("  #{} (step {}): {}\n", n.id, s, n.text));
                } else {
                    out.push_str(&format!("  #{}: {}\n", n.id, n.text));
                }
            }
        }

        if self.step_summaries.len() > recent_full_window {
            let older_count = self.step_summaries.len() - recent_full_window;
            out.push_str(&format!(
                "\n[EARLIER STEPS TRAJECTORY SUMMARY (steps 1..{}, compressed 1-line/step)]:\n",
                older_count
            ));
            for line in &self.step_summaries[..older_count] {
                out.push_str("  - ");
                out.push_str(line);
                out.push('\n');
            }
        }

        out
    }

    /// Render collected notes into Markdown (useful as fallback deliverable if budget expires).
    pub fn format_notes_markdown(&self) -> String {
        if self.notes.is_empty() {
            return String::new();
        }
        let mut out = String::from("### 已收集的关键笔记\n\n");
        for n in &self.notes {
            out.push_str(&format!("- **#{}** {}\n", n.id, n.text));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_checklist_notes_and_older_trajectory_without_losing_step1_facts() {
        let mut nb = TaskNotebook::new("总结前10篇帖子");
        assert_eq!(nb.set_plan(["打开小红书", "搜索 stepfun", "逐篇记录标题", "汇总输出"]), 4);
        assert!(nb.set_checked(1, true));
        assert!(nb.set_checked(2, true));
        assert_eq!(nb.completion_stats(), (2, 4));

        assert_eq!(nb.add_note(Some(3), "帖子1: Step 5 深度评测 | 作者: AI雷达"), Some(1));
        // Exact consecutive duplicate is ignored
        assert_eq!(nb.add_note(Some(3), "帖子1: Step 5 深度评测 | 作者: AI雷达"), Some(1));
        assert_eq!(nb.notes.len(), 1);

        // Add 12 step summaries; with recent_full_window=8, steps 1..4 must appear in trajectory summary!
        for s in 1..=12 {
            nb.add_step_summary(format!("Step {s}: visited post {s} -> OK"));
        }

        let anchor = nb.format_prompt_anchor(8);
        assert!(anchor.contains("COMPLETION ANCHOR (2/4 done)"));
        assert!(anchor.contains("[x] 1. 打开小红书"));
        assert!(anchor.contains("[ ] 3. 逐篇记录标题"));
        assert!(anchor.contains("帖子1: Step 5 深度评测"));
        assert!(anchor.contains("steps 1..4"));
        assert!(anchor.contains("Step 1: visited post 1"));
        assert!(!anchor.contains("Step 12: visited post 12"));
    }
}
