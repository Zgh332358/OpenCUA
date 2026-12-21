//! Adaptive Step Budget Governor (`StepGovernor`) for long-horizon Computer-Use tasks.
//!
//! Solves the classic CUA dilemma between fixed short caps (cutting off multi-page tasks early)
//! and huge blind caps (burning 100 API calls stuck in a loop):
//! 1. Raises hard step ceiling to `HARD_MAX_STEPS = 100`.
//! 2. Starts with the user's configured initial budget and **auto-extends** in `+15` step chunks
//!    up to `100` whenever recent steps show genuine forward progress (visual change or tool progress).
//! 3. Applies **two independent circuit breakers** so a 100-step ceiling never burns tokens in a dead loop:
//!    - Consecutive unchanged GUI screen frames (`MAX_STAGNANT_GUI_STREAK = 4`).
//!    - Consecutive identical action batches (`MAX_REPEAT_STREAK = 4`).
//! 4. Injects a **3-step wrap-up countdown** near the hard ceiling so the model synthesizes its final
//!    Markdown report cleanly instead of getting abruptly cut off.

pub const HARD_MAX_STEPS: usize = 100;
pub const EXTEND_CHUNK_STEPS: usize = 15;
pub const MAX_STAGNANT_GUI_STREAK: u8 = 4;
pub const MAX_REPEAT_STREAK: u8 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObservationVerdict {
    Ok,
    Warn(String),
    CircuitBreak(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepTransition {
    Continue,
    Warn(String),
    Extended {
        new_budget: usize,
        hard_cap: usize,
        extensions: usize,
    },
    BudgetReached {
        final_budget: usize,
    },
    CircuitBreak(String),
}

#[derive(Debug, Clone)]
pub struct StepGovernor {
    pub budget: usize,
    pub hard_cap: usize,
    pub adaptive: bool,
    pub extensions: usize,
    stagnant_gui_streak: u8,
    repeat_action_streak: u8,
    last_action_sig: String,
    recent_progress: [bool; 5],
    progress_cursor: usize,
    progress_seen: usize,
}

impl StepGovernor {
    pub fn new(initial_steps: usize, adaptive: bool) -> Self {
        let budget = initial_steps.clamp(1, HARD_MAX_STEPS);
        let hard_cap = if adaptive { HARD_MAX_STEPS } else { budget };
        Self {
            budget,
            hard_cap,
            adaptive,
            extensions: 0,
            stagnant_gui_streak: 0,
            repeat_action_streak: 0,
            last_action_sig: String::new(),
            recent_progress: [false; 5],
            progress_cursor: 0,
            progress_seen: 0,
        }
    }

    pub fn current_budget(&self) -> usize {
        self.budget
    }

    pub fn stagnant_streak(&self) -> u8 {
        self.stagnant_gui_streak
    }

    /// Evaluate post-action visual change after an observation cycle.
    pub fn on_screen_observation(
        &mut self,
        last_step_was_gui: bool,
        changed: bool,
        is_dry_run: bool,
    ) -> ObservationVerdict {
        if last_step_was_gui && !changed && !is_dry_run {
            self.stagnant_gui_streak = self.stagnant_gui_streak.saturating_add(1);
            if self.stagnant_gui_streak >= MAX_STAGNANT_GUI_STREAK {
                return ObservationVerdict::CircuitBreak(format!(
                    "连续 {} 步桌面操作后画面无变化，智能步数调控已自动熔断（请检查是否存在登录弹窗、验证码或坐标偏差）",
                    self.stagnant_gui_streak
                ));
            }
            return ObservationVerdict::Warn(format!(
                "Your previous GUI action did NOT change the screen (stagnant count={}/{}). Inspect the red-white click crosshair & 100px coordinate ruler grid carefully, adjust (x, y), or call `inspect X Y W H` to zoom in. If blocked by a login modal/CAPTCHA, emit `done` and inform the user.",
                self.stagnant_gui_streak, MAX_STAGNANT_GUI_STREAK
            ));
        }

        if changed {
            self.stagnant_gui_streak = 0;
        }
        ObservationVerdict::Ok
    }

    /// Record one completed step's outcome and decide whether to continue, warn, auto-extend, or break.
    pub fn record_step_outcome(
        &mut self,
        step: usize,
        action_sig: &str,
        batch_ok: bool,
        made_progress: bool,
    ) -> StepTransition {
        self.recent_progress[self.progress_cursor] = made_progress;
        self.progress_cursor = (self.progress_cursor + 1) % self.recent_progress.len();
        self.progress_seen = (self.progress_seen + 1).min(self.recent_progress.len());

        let sig = action_sig.trim();
        if !sig.is_empty() && sig == self.last_action_sig {
            self.repeat_action_streak = self.repeat_action_streak.saturating_add(1);
        } else {
            self.last_action_sig = sig.to_string();
            self.repeat_action_streak = if sig.is_empty() { 0 } else { 1 };
        }

        if self.repeat_action_streak >= MAX_REPEAT_STREAK {
            return StepTransition::CircuitBreak(format!(
                "连续 {} 步重复执行完全相同的动作，智能步数调控已触发防死循环熔断",
                self.repeat_action_streak
            ));
        }

        if step < self.budget {
            if self.repeat_action_streak >= 2 {
                return StepTransition::Warn(format!(
                    "Loop warning: you repeated the exact same action {} times in a row (circuit break at {}). Try a different strategy, scroll further, adjust coordinates, or emit `done`.",
                    self.repeat_action_streak, MAX_REPEAT_STREAK
                ));
            }
            return StepTransition::Continue;
        }

        // Reached current soft budget -> decide whether to auto-extend up to hard_cap (100).
        let progress_count = self.recent_progress[..self.progress_seen]
            .iter()
            .filter(|&&p| p)
            .count();
        let healthy_progress = batch_ok
            && self.stagnant_gui_streak == 0
            && self.repeat_action_streak < 2
            && progress_count >= 2;

        if self.adaptive && self.budget < self.hard_cap && healthy_progress {
            self.budget = (self.budget + EXTEND_CHUNK_STEPS).min(self.hard_cap);
            self.extensions += 1;
            return StepTransition::Extended {
                new_budget: self.budget,
                hard_cap: self.hard_cap,
                extensions: self.extensions,
            };
        }

        StepTransition::BudgetReached {
            final_budget: self.budget,
        }
    }

    /// Format a concise budget status string for the LLM prompt, including a 3-step wrap-up warning
    /// near the ceiling so the model delivers a complete Markdown summary before termination.
    pub fn prompt_budget_line(&self, step: usize) -> String {
        let remaining_to_hard = self.hard_cap.saturating_sub(step);
        if remaining_to_hard <= 2 {
            format!(
                "Step: {step}/{} [FINAL BUDGET: {} step(s) left — wrap up now and emit `done` with everything collected so far!]",
                self.hard_cap,
                remaining_to_hard + 1
            )
        } else if self.adaptive && self.budget < self.hard_cap {
            format!(
                "Step: {step}/{} (adaptive governor: auto-extends up to {} while making forward progress)",
                self.budget, self.hard_cap
            )
        } else {
            format!("Step: {step}/{}", self.budget)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raises_ceiling_to_100_and_auto_extends_when_making_progress() {
        let mut gov = StepGovernor::new(30, true);
        assert_eq!(gov.budget, 30);
        assert_eq!(gov.hard_cap, 100);

        // Simulate steady forward progress up to step 30 -> should auto-extend to 45
        for s in 1..=29 {
            let sig = format!("click {}", 100 + s);
            assert_eq!(gov.record_step_outcome(s, &sig, true, true), StepTransition::Continue);
        }
        assert_eq!(
            gov.record_step_outcome(30, "scroll 480 400 -420", true, true),
            StepTransition::Extended {
                new_budget: 45,
                hard_cap: 100,
                extensions: 1,
            }
        );
        assert_eq!(gov.budget, 45);

        // User can also start directly at 100
        let gov100 = StepGovernor::new(150, true);
        assert_eq!(gov100.budget, 100);
        assert!(gov100.prompt_budget_line(99).contains("FINAL BUDGET"));
    }

    #[test]
    fn circuit_breaks_on_repeated_identical_action_or_stagnant_gui() {
        let mut gov = StepGovernor::new(100, true);
        assert_eq!(gov.record_step_outcome(1, "click 100 100", true, false), StepTransition::Continue);
        assert!(matches!(gov.record_step_outcome(2, "click 100 100", true, false), StepTransition::Warn(_)));
        assert!(matches!(gov.record_step_outcome(3, "click 100 100", true, false), StepTransition::Warn(_)));
        assert!(matches!(
            gov.record_step_outcome(4, "click 100 100", true, false),
            StepTransition::CircuitBreak(_)
        ));

        let mut gov2 = StepGovernor::new(100, true);
        for _ in 0..3 {
            assert!(matches!(
                gov2.on_screen_observation(true, false, false),
                ObservationVerdict::Warn(_)
            ));
        }
        assert!(matches!(
            gov2.on_screen_observation(true, false, false),
            ObservationVerdict::CircuitBreak(_)
        ));
    }

    #[test]
    fn does_not_extend_when_adaptive_disabled_or_no_progress() {
        let mut fixed = StepGovernor::new(10, false);
        for s in 1..=9 {
            assert_eq!(
                fixed.record_step_outcome(s, &format!("act {s}"), true, true),
                StepTransition::Continue
            );
        }
        assert_eq!(
            fixed.record_step_outcome(10, "act 10", true, true),
            StepTransition::BudgetReached { final_budget: 10 }
        );
    }
}
