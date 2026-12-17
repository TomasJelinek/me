//! Sorting a list by its column headings: the sort a click on a heading asks for, and
//! the order of text the way people read it. The Slint lists only send which heading
//! was clicked; their presenters sort and keep the selected row by its identity.
use std::cmp::Ordering;

/// A list sorted by one of its columns, numbered as its headings are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ColumnSort {
    pub(crate) column: usize,
    pub(crate) descending: bool,
}

impl ColumnSort {
    /// The sort a click on the heading of `column` asks for: that column ascending, or
    /// the other direction when the list is sorted by that column already.
    pub(crate) fn clicked(sorted: Option<Self>, column: usize) -> Self {
        Self {
            column,
            descending: sorted.is_some_and(|sorted| sorted.column == column && !sorted.descending),
        }
    }

    /// `order` (ascending) in this sort's direction.
    pub(crate) fn direct(self, order: Ordering) -> Ordering {
        if self.descending {
            order.reverse()
        } else {
            order
        }
    }

    /// The heading the list shows as sorted, and its direction, for Slint (-1: none).
    pub(crate) fn shown(sort: Option<Self>) -> (i32, bool) {
        sort.map_or((-1, false), |sort| {
            (i32::try_from(sort.column).unwrap_or(-1), sort.descending)
        })
    }
}

/// Text in reading order: letter case aside and runs of digits by their value (`2` before
/// `10`), then exactly, so that only equal texts compare equal.
pub(crate) fn text(left: &str, right: &str) -> Ordering {
    let (mut a, mut b) = (left, right);
    loop {
        match (a.chars().next(), b.chars().next()) {
            (None, None) => return left.cmp(right),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, rest_a) = digits(a);
                let (y, rest_b) = digits(b);
                let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
                if order != Ordering::Equal {
                    return order;
                }
                (a, b) = (rest_a, rest_b);
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
            }
        }
    }
}

/// The run of ASCII digits `text` starts with, and the rest.
fn digits(text: &str) -> (&str, &str) {
    text.split_at(
        text.find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_sorts_ascending_and_a_second_click_turns_the_direction() {
        let first = ColumnSort::clicked(None, 2);
        assert_eq!(
            first,
            ColumnSort {
                column: 2,
                descending: false
            }
        );
        let second = ColumnSort::clicked(Some(first), 2);
        assert!(second.descending);
        assert!(!ColumnSort::clicked(Some(second), 2).descending);
        // Another column starts ascending.
        assert_eq!(ColumnSort::clicked(Some(second), 0).column, 0);
        assert!(!ColumnSort::clicked(Some(second), 0).descending);
        assert_eq!(ColumnSort::shown(Some(second)), (2, true));
        assert_eq!(ColumnSort::shown(None), (-1, false));
        assert_eq!(second.direct(Ordering::Less), Ordering::Greater);
    }

    #[test]
    fn text_ignores_case_and_orders_numbers_by_value() {
        let mut names = [
            "file10.txt",
            "File2.txt",
            "file2.txt",
            "file1.txt",
            "Ärger",
            "apple",
            "file02.txt",
            "",
            "zeta",
        ];
        names.sort_by(|a, b| text(a, b));
        assert_eq!(
            names,
            [
                "",
                "apple",
                "file1.txt",
                // Equal as read: then exactly.
                "File2.txt",
                "file02.txt",
                "file2.txt",
                "file10.txt",
                "zeta",
                "Ärger",
            ]
        );
        assert_eq!(text("1.10.0", "1.9.3"), Ordering::Greater);
        assert_eq!(text("same", "same"), Ordering::Equal);
    }
}
