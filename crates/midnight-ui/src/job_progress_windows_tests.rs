use super::*;

fn ended(state: &str, completed: bool, failed: bool, outcome: &str) -> OperationRow {
    OperationRow {
        state: state.into(),
        completed,
        failed,
        transfer_outcome: outcome.into(),
        ..OperationRow::default()
    }
}

/// Warnings alone do not hold a Copy, Move or Delete's window at its end: Jobs keeps
/// how the job ended.
#[test]
fn a_job_completed_with_warnings_closes_and_opens_no_window() {
    let warned = ended(
        "Completed with warnings",
        true,
        false,
        "Files copied: 2\n1 skipped item was not copied.",
    );
    assert!(completed_without_errors(&warned));
    assert!(!worth_a_window(&warned, false));
    let clean = ended("Completed", true, false, "");
    assert!(completed_without_errors(&clean));
    assert!(!worth_a_window(&clean, false));
}

/// Errors, a failure, a question and a cancellation keep or open the window.
#[test]
fn errors_questions_and_cancellations_keep_the_window() {
    for row in [
        ended("Completed with errors", false, true, "Files copied: 1"),
        ended("Failed", false, true, ""),
        // A Move's source kept in a temporary location: completed, but failed.
        ended("Completed with warnings", true, true, "Files moved: 1"),
        ended(
            "Cancelled",
            false,
            false,
            "Copy cancelled; nothing was copied.",
        ),
        OperationRow {
            attention: true,
            ..ended("Completed with warnings", true, false, "Files copied: 2")
        },
        OperationRow {
            active: true,
            ..OperationRow::default()
        },
    ] {
        assert!(worth_a_window(&row, false), "{}", row.state);
        assert!(!worth_a_window(&row, true), "{}", row.state);
        assert!(!completed_without_errors(&row), "{}", row.state);
    }
}
