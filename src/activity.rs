use crate::transfer::{Action, State, Summary};

pub fn state_label(state: State) -> &'static str {
    match state {
        State::Queued => "Queued",
        State::Working => "Working",
        State::NeedsDecision => "Needs a decision",
        State::Copied => "Copied",
        State::Moved => "Moved",
        State::Skipped => "Skipped",
        State::Unfinished => "Unfinished",
        State::OriginalRemains => "Copied, original remains",
        State::NeedsInspection => "Needs inspection",
    }
}
pub fn summary_label(s: &Summary) -> String {
    let mut parts = Vec::new();
    for (n, label) in [
        (
            s.completed,
            if s.action == Action::Copy {
                "copied"
            } else {
                "moved"
            },
        ),
        (
            s.conflicts,
            if s.conflicts == 1 {
                "needs a decision"
            } else {
                "need a decision"
            },
        ),
        (s.unfinished, "unfinished"),
        (s.skipped, "skipped"),
        (
            s.original_remains,
            if s.original_remains == 1 {
                "original remains"
            } else {
                "originals remain"
            },
        ),
        (
            s.inspection,
            if s.inspection == 1 {
                "needs inspection"
            } else {
                "need inspection"
            },
        ),
        (s.working, "in progress"),
        (s.queued, "queued"),
    ] {
        if n > 0 {
            parts.push(format!("{n} {label}"));
        }
    }
    if parts.is_empty() {
        "Preparing…".into()
    } else {
        parts.join("  ·  ")
    }
}
