//! Read-only comparison selections retain exact tree occurrence identity.
use super::*;

pub(super) fn selection_ready(pane: &Pane) -> bool {
    if pane.tree_view().is_some() {
        pane.tree_input_ready()
            && pane.tree.preview.is_empty()
            && pane.tree.resolved == pane.tree.revision
    } else {
        !pane.selection_rebase_pending
            && pane.selection_applied == pane.selection_revision
            && !pane.selection_deferred.any()
    }
}

pub(super) fn result_matches(result: &CompareResult) -> bool {
    result.request.sides.iter().enumerate().all(|(slot, side)| {
        Arc::ptr_eq(result.selections[slot].basis(), &side.view)
            && match (&side.tree, &result.tree_replacements[slot]) {
                (None, None) => true,
                (Some(view), Some(selection)) => {
                    selection.matches_origin(view)
                        && selection.bits() == result.selections[slot].bits()
                }
                _ => false,
            }
    })
}

/// Select differences in an inline tree shown since the comparison (a folder
/// expanded or collapsed): the compared rows that differ, by path, among its rows.
/// Linear in the tree's rows, which are bounded (`TreeProjection::MAX_ROWS`).
pub(super) fn differences(
    view: &Arc<TreeProjection>,
    differences: &SelectionSnapshot,
) -> Result<Arc<TreeSelectionReplacement>, &'static str> {
    let rows = differences.carried_to(view.index.directory.clone())?;
    let selection = TreeSelectionSnapshot::from_bits(view.clone(), rows.bits().to_vec())?;
    TreeSelectionReplacement::from_snapshot(&selection).map(Arc::new)
}
