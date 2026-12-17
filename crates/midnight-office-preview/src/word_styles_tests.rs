use super::{
    Counter, Counters, Format, LEVELS, Level, List, Numbered, Numbering, Style, Styles,
    bullet_symbol, heading_name, letters, roman,
};
use std::collections::BTreeMap;

fn level(format: Format, text: &str) -> Option<Level> {
    Some(Level {
        format,
        text: text.to_owned(),
        start: 1,
        legal: false,
    })
}

fn numbering() -> Numbering {
    let mut result = Numbering::default();
    let mut decimal = vec![None; LEVELS];
    decimal[0] = level(Format::Decimal, "%1.");
    decimal[1] = level(Format::LowerLetter, "%2)");
    decimal[2] = level(Format::LowerRoman, "%3.");
    let mut outline = vec![None; LEVELS];
    outline[0] = level(Format::Decimal, "%1");
    outline[1] = level(Format::Decimal, "%1.%2");
    let mut bullets = vec![None; LEVELS];
    bullets[0] = level(Format::Bullet, "\u{f0b7}");
    bullets[1] = level(Format::Bullet, "o");
    result.definitions.insert(0, decimal);
    result.definitions.insert(1, outline);
    result.definitions.insert(2, bullets);
    for (id, definition, restart) in [(1, 0, None), (2, 2, None), (3, 1, None), (4, 0, Some(1))] {
        let mut starts = [None; LEVELS];
        starts[0] = restart;
        result.lists.insert(id, List { definition, starts });
    }
    result
}

fn labels(numbering: &Numbering, paragraphs: &[(u32, u8)]) -> Vec<String> {
    let mut counters = Counters::default();
    paragraphs
        .iter()
        .map(|(list, level)| {
            numbering
                .next(
                    &mut counters,
                    Numbered {
                        list: Some(*list),
                        level: Some(*level),
                    },
                    true,
                )
                .map_or_else(|| "-".to_owned(), |item| item.label)
        })
        .collect()
}

#[test]
fn numbered_lists_count_levels_restart_deeper_levels_and_continue_their_definition() {
    let numbering = numbering();
    assert_eq!(
        labels(
            &numbering,
            &[
                (1, 0),
                (1, 0),
                (1, 1),
                (1, 1),
                (1, 2),
                (1, 0),
                (1, 1),
                (0, 0),
                (1, 0)
            ]
        ),
        ["1.", "2.", "a)", "b)", "i.", "3.", "a)", "-", "4."]
    );
    // List 4 shares definition 0 but restarts it; list 1 continues its own count.
    assert_eq!(
        labels(&numbering, &[(1, 0), (1, 0), (4, 0), (4, 0), (1, 0)]),
        ["1.", "2.", "1.", "2.", "3."]
    );
    assert_eq!(
        labels(&numbering, &[(3, 0), (3, 1), (3, 1), (3, 0), (3, 1)]),
        ["1", "1.1", "1.2", "2", "2.1"]
    );
    assert_eq!(
        labels(&numbering, &[(2, 0), (2, 1), (99, 0), (1, 8)]),
        ["\u{2022}", "\u{25e6}", "\u{2022}", "\u{2022}"],
        "symbol bullets, undefined lists and levels"
    );
}

#[test]
fn counters_belong_to_definitions_unless_restarted() {
    let mut counters = Counters::default();
    let numbering = numbering();
    let list = |id| Numbered {
        list: Some(id),
        level: None,
    };
    numbering.next(&mut counters, list(1), true);
    numbering.next(&mut counters, list(4), false);
    assert!(counters.0.contains_key(&Counter::Definition(0)));
    assert!(counters.0.contains_key(&Counter::Instance(4)));
}

#[test]
fn headings_come_from_names_outline_levels_and_based_on_chains() {
    let mut styles = BTreeMap::new();
    let style = |heading, outline, based_on: Option<&str>| Style {
        heading,
        outline,
        based_on: based_on.map(str::to_owned),
        numbering: Numbered::default(),
    };
    styles.insert("Nadpis1".into(), style(Some(0), Some(0), None));
    styles.insert("Nzev".into(), style(Some(0), None, None));
    styles.insert("Custom".into(), style(None, Some(2), None));
    styles.insert("Derived".into(), style(None, None, Some("Custom")));
    styles.insert("Obsah".into(), style(None, Some(9), Some("Nadpis1")));
    styles.insert("Loop".into(), style(None, None, Some("Loop")));
    let resolved = Styles::resolve(styles, None, BTreeMap::new());
    for (id, outline, expected) in [
        (Some("Nadpis1"), None, 1),
        (Some("Nzev"), None, 1),
        (Some("Custom"), None, 3),
        (Some("Derived"), None, 3),
        (Some("Obsah"), None, 0),
        (Some("Loop"), None, 0),
        (None, Some(1), 2),
        (Some("Nadpis1"), Some(9), 0),
        (Some("Heading2"), None, 2),
        (Some("Heading7"), None, 6),
        (Some("Unknown"), None, 0),
    ] {
        assert_eq!(
            resolved.heading(id, outline),
            expected,
            "{id:?} {outline:?}"
        );
    }
    assert_eq!(heading_name("heading 3"), Some(2));
    assert_eq!(heading_name("Heading 10"), None);
    assert_eq!(heading_name("headings"), None);
    assert_eq!(heading_name("Title"), Some(0));
}

#[test]
fn style_numbering_is_completed_by_the_paragraph() {
    let mut styles = BTreeMap::new();
    styles.insert(
        "ListNumber".into(),
        Style {
            numbering: Numbered {
                list: Some(3),
                level: Some(1),
            },
            ..Style::default()
        },
    );
    styles.insert(
        "Child".into(),
        Style {
            based_on: Some("ListNumber".into()),
            ..Style::default()
        },
    );
    let styles = Styles::resolve(styles, Some("Child"), BTreeMap::new());
    let own = |list, level| Numbered { list, level };
    let result = styles.numbering(Some("Child"), own(None, Some(2)));
    assert_eq!((result.list, result.level), (Some(3), Some(2)));
    let result = styles.numbering(Some("Child"), own(Some(0), None));
    assert_eq!((result.list, result.level), (Some(0), Some(1)));
    let result = styles.numbering(None, own(None, None));
    assert_eq!(
        (result.list, result.level),
        (Some(3), Some(1)),
        "default style"
    );
    let result = styles.numbering(Some("Unknown"), own(None, None));
    assert_eq!((result.list, result.level), (None, None));
}

#[test]
fn counter_spellings() {
    assert_eq!(roman(1994), "MCMXCIV");
    assert_eq!(roman(4000), "4000");
    assert_eq!(letters(1), "A");
    assert_eq!(letters(27), "AA");
    assert_eq!(letters(u32::MAX).len(), 32);
    assert_eq!(bullet_symbol("\u{f0a7}"), "\u{25aa}");
    assert_eq!(bullet_symbol("–"), "–");
    assert_eq!(bullet_symbol(""), "\u{2022}");
}
