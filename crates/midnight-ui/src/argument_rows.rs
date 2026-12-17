//! Literal argument mutations shared by the program settings forms.
use slint::{Model, ModelRc, SharedString, VecModel};

const MAX_ARGUMENTS: usize = 64;

pub(crate) fn sync(model: ModelRc<SharedString>, values: &[String]) -> ModelRc<SharedString> {
    if let Some(rows) = model.as_any().downcast_ref::<VecModel<SharedString>>() {
        while rows.row_count() > values.len() {
            rows.remove(rows.row_count() - 1);
        }
        for (index, value) in values.iter().enumerate() {
            if index == rows.row_count() {
                rows.push(value.as_str().into());
            } else if rows.row_data(index).as_deref() != Some(value.as_str()) {
                rows.set_row_data(index, value.as_str().into());
            }
        }
        model
    } else {
        ModelRc::new(VecModel::from(
            values.iter().map(|v| v.as_str().into()).collect::<Vec<_>>(),
        ))
    }
}

pub(crate) fn change(values: &mut Vec<String>, operation: i32, row: i32, text: &str) -> bool {
    let index = usize::try_from(row).ok();
    match operation {
        0 => {
            let Some(value) = index.and_then(|i| values.get_mut(i)) else {
                return false;
            };
            if value == text {
                return false;
            }
            *value = text.into();
        }
        1 if values.len() < MAX_ARGUMENTS => values.push(text.into()),
        2 => {
            let Some(index) = index.filter(|i| *i < values.len()) else {
                return false;
            };
            values.remove(index);
        }
        -1 | 3 => {
            let step = if operation == -1 { -1 } else { 1 };
            return row
                .checked_add(step)
                .is_some_and(|to| reorder(values, row, to));
        }
        _ => return false,
    }
    true
}

/// Move one occurrence to its final index, keeping the intervening arguments in order.
pub(crate) fn reorder(values: &mut [String], from: i32, to: i32) -> bool {
    let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
        return false;
    };
    if from >= values.len() || to >= values.len() || from == to {
        return false;
    }
    if from < to {
        values[from..=to].rotate_left(1);
    } else {
        values[to..=from].rotate_right(1);
    }
    true
}

pub(crate) fn duplicate(values: &mut Vec<String>, row: i32) -> bool {
    let Ok(index) = usize::try_from(row) else {
        return false;
    };
    if index >= values.len() || values.len() >= MAX_ARGUMENTS {
        return false;
    }
    values.insert(index + 1, values[index].clone());
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arbitrary_moves_and_adjacent_duplicates_preserve_literal_values_and_bounds() {
        let mut values = vec!["a b".into(), "".into(), "文档".into(), "\"x\"".into()];
        assert!(reorder(&mut values, 0, 3));
        assert_eq!(values, ["", "文档", "\"x\"", "a b"]);
        assert!(reorder(&mut values, 2, 0));
        assert!(duplicate(&mut values, 1));
        assert_eq!(values, ["\"x\"", "", "", "文档", "a b"]);
        let before = values.clone();
        for (from, to) in [(-1, 0), (0, 5), (5, 0), (4, 4)] {
            assert!(!reorder(&mut values, from, to));
        }
        assert!(!duplicate(&mut values, 5));
        assert_eq!(values, before);
        values.resize(64, String::new());
        assert!(!duplicate(&mut values, 0));
        assert_eq!(values.len(), 64);
    }

    #[test]
    fn edits_keep_empty_unicode_and_whitespace_as_distinct_arguments() {
        let mut values = vec!["one two".into(), "".into(), "文档".into()];
        assert!(change(&mut values, 0, 1, " \"x\" "));
        assert!(change(&mut values, -1, 2, ""));
        assert_eq!(values, ["one two", "文档", " \"x\" "]);
        assert!(change(&mut values, 1, 0, ""));
        assert_eq!(values.last().unwrap(), "");
        let before = values.clone();
        assert!(!change(&mut values, 2, -1, ""));
        assert!(!change(&mut values, 3, 3, ""));
        assert_eq!(values, before);
    }
    #[test]
    fn insertion_budget_does_not_truncate_existing_arguments() {
        let mut values = vec![String::new(); 64];
        assert!(!change(&mut values, 1, 0, "extra"));
        assert_eq!(values.len(), 64);
    }
}
