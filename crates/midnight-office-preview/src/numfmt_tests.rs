use super::{Code, NumberFormats, stored_number};
use std::time::Instant;

fn format(value: f64, code: &str, date1904: bool) -> Option<String> {
    Code::parse(code).show(value, date1904)
}

fn show(value: f64, code: &str) -> String {
    format(value, code, false).unwrap()
}

#[test]
fn general_hides_binary_noise_and_switches_to_scientific_like_excel() {
    for (value, expected) in [
        (0.0, "0"),
        (0.30000000000000004, "0.3"),
        (23987.999999999996, "23988"),
        (1234567.891, "1234567.891"),
        (-1234.5, "-1234.5"),
        (45292.0, "45292"),
        (0.001, "0.001"),
        (12345678901.0, "12345678901"),
        (123456789012345.0, "1.23457E+14"),
        (6.02214076e23, "6.02214E+23"),
        (1e15, "1E+15"),
        (1.5e-12, "1.5E-12"),
        // At most 11 characters, as in a standard-width column.
        (0.1234567891, "0.123456789"),
        (0.0001234567891, "0.000123457"),
        (0.00001, "0.00001"),
        (0.000015, "0.000015"),
        (1.234567891e-5, "1.23457E-05"),
        (-1.234567891e-5, "-1.23457E-05"),
        (1e-9, "0.000000001"),
        (1.5e-9, "1.5E-09"),
    ] {
        assert_eq!(show(value, "General"), expected, "{value}");
    }
}

#[test]
fn fixed_decimals_thousands_percent_and_scaling() {
    for (value, code, expected) in [
        (1200.0, "#,##0", "1,200"),
        (23987.999999999996, "#,##0.00", "23,988.00"),
        (1234567.891, "#,##0.00", "1,234,567.89"),
        (2.675, "0.00", "2.68"),
        (0.0, "#,##0", "0"),
        (0.5, "#.##", ".5"),
        (5.0, "#.##", "5."),
        (42.0, "00000", "00042"),
        (0.23417777126958556, "0.00%", "23.42%"),
        (1.0, "0%", "100%"),
        (0.1234, "0.0%", "12.3%"),
        (-0.5, "0.00%", "-50.00%"),
        (123456789.0, "#,##0,\"k\"", "123,457k"),
        (1234567.0, "#,##0.0,,\"M\"", "1.2M"),
        (1234.0, "0.00,\"K\"", "1.23K"),
        (12_200_000.0, "#,###.0,", "12,200.0"),
        (1234.0, "0,.0", "1.2"),
        (1234.5, "0.0 ,", "1234.5 ,"),
        (5551234.0, "###-####", "555-1234"),
        (1.23456, "0.000", "1.235"),
        (1.5, "0.0?", "1.5"),
    ] {
        assert_eq!(show(value, code), expected, "{value} {code}");
    }
}

#[test]
fn sections_literals_currencies_and_colours() {
    for (value, code, expected) in [
        (19.99, "#,##0.00\\ \"Kč\"", "19.99 Kč"),
        (1500.0, "[$€-407]\\ #,##0.00", "€ 1,500.00"),
        (-1234.5, "#,##0.00;[Red]\\-#,##0.00", "-1,234.50"),
        (1234.5, "#,##0.00;[Red]\\-#,##0.00", "1,234.50"),
        (-1234.0, "#,##0 ;(#,##0)", "(1,234)"),
        (-1234.0, "#,##0", "-1,234"),
        (0.0, "0;-0;\"zero\"", "zero"),
        (0.0, "0;-0;", ""),
        (5.0, ";;;", ""),
        (
            1234.5,
            r#"_(* #,##0.00_);_(* \(#,##0.00\);_(* "-"??_);_(@_)"#,
            "1,234.50",
        ),
        (
            0.0,
            r#"_(* #,##0.00_);_(* \(#,##0.00\);_(* "-"??_);_(@_)"#,
            "-",
        ),
        (
            -7.0,
            r#"_(* #,##0.00_);_(* \(#,##0.00\);_(* "-"??_);_(@_)"#,
            "(7.00)",
        ),
        (150.0, "[>=100]\"big\";\"small\"", "big"),
        (12345.0, "@", "12345"),
    ] {
        assert_eq!(show(value, code), expected, "{value} {code}");
    }
}

#[test]
fn scientific_notation() {
    for (value, code, expected) in [
        (6.02214076e23, "0.00E+00", "6.02E+23"),
        (0.001, "0.00E+00", "1.00E-03"),
        (9.999, "0.00E+00", "1.00E+01"),
        (12345.0, "##0.0E+0", "12.3E+3"),
        (0.0, "0.00E+00", "0.00E+00"),
    ] {
        assert_eq!(show(value, code), expected, "{value} {code}");
    }
}

#[test]
fn dates_and_times_from_serials() {
    for (value, code, expected) in [
        (45292.0, "yyyy-mm-dd", "2024-01-01"),
        (45630.0, "[$-405]d\\.\\ mmmm\\ yyyy", "4. December 2024"),
        (45630.0, "d-mmm-yy", "4-Dec-24"),
        (45630.0, "dddd, mmmm d", "Wednesday, December 4"),
        (45630.5, "dd/mm/yyyy\\ hh:mm:ss", "04/12/2024 12:00:00"),
        (46360.75, "yyyy-mm-dd h:mm", "2026-12-04 18:00"),
        (0.5625, "h:mm", "13:30"),
        (0.5625, "h:mm AM/PM", "1:30 PM"),
        (0.0, "h:mm:ss AM/PM", "12:00:00 AM"),
        (1.5, "[h]:mm:ss", "36:00:00"),
        (0.000_011_574_074_074_074_073, "mm:ss.0", "00:01.0"),
        (0.999_999_9, "h:mm", "0:00"),
        (60.0, "yyyy-mm-dd", "1900-02-29"),
        (59.0, "yyyy-mm-dd", "1900-02-28"),
        (61.0, "yyyy-mm-dd", "1900-03-01"),
        (1.0, "yyyy-mm-dd", "1900-01-01"),
        (2_958_465.0, "yyyy-mm-dd", "9999-12-31"),
        (2_958_465.5, "yyyy-mm-dd h:mm", "9999-12-31 12:00"),
    ] {
        assert_eq!(show(value, code), expected, "{value} {code}");
    }
    assert_eq!(format(-1.0, "yyyy-mm-dd", false), None);
    assert_eq!(format(2_958_466.0, "yyyy-mm-dd", false), None);
    assert_eq!(
        format(0.0, "yyyy-mm-dd", true).unwrap(),
        "1904-01-01",
        "1904 date system"
    );
    assert_eq!(format(43830.0, "yyyy-mm-dd", true).unwrap(), "2024-01-01");
    // 31 December 9999 is 1,462 days earlier in the 1904 system.
    assert_eq!(
        format(2_957_003.0, "yyyy-mm-dd", true).unwrap(),
        "9999-12-31"
    );
    assert_eq!(format(2_957_004.0, "yyyy-mm-dd", true), None);
    assert_eq!(
        format(2_958_465.999_999_999, "yyyy-mm-dd h:mm", false),
        None
    );
}

#[test]
fn built_in_ids_and_unknown_styles() {
    let formats = NumberFormats {
        cell_formats: vec![0, 14, 10, 4, 22, 49, 9999],
        custom: Default::default(),
        date1904: false,
    };
    let mut page = formats.page();
    let mut shown =
        |style, value| stored_number(value).and_then(|value| page.display(style, value));
    assert_eq!(shown(0, "0.30000000000000004").unwrap(), "0.3");
    assert_eq!(shown(1, "45292").unwrap(), "2024-01-01");
    assert_eq!(shown(2, "0.125").unwrap(), "12.50%");
    assert_eq!(shown(3, "1234.5").unwrap(), "1,234.50");
    assert_eq!(shown(4, "45630.5").unwrap(), "2024-12-04 12:00");
    assert_eq!(shown(5, "12345").unwrap(), "12345");
    assert_eq!(shown(6, "2.5").unwrap(), "2.5", "unknown ID is General");
    assert_eq!(shown(70, "2.5").unwrap(), "2.5", "missing cell format");
    assert_eq!(shown(1, "-3"), None, "no negative dates");
    assert_eq!(shown(0, "NaN"), None);
    assert_eq!(shown(0, "inf"), None);
    assert_eq!(shown(0, "text"), None);
}

#[test]
fn hostile_codes_stay_bounded_and_never_panic() {
    let long = format!("0.{}", "0".repeat(500));
    assert_eq!(show(1.5, &long).len(), 2 + 30, "at most 30 decimals");
    for code in [
        "",
        "\"",
        "[",
        "\\",
        "_",
        "*",
        "A",
        "A€",
        "a/p€",
        "[$",
        "[$-",
        "[>",
        "E+",
        "0E+",
        "0.0E",
        "yyyy\"",
        "[hhhhh]",
        "mmmmmmmm",
        "0,,,,,,,,,,,,,,,,",
        "#,##0.0#;",
        ";;;;;;;",
        "€€€0",
        "0/0",
        "# ?/?",
        "[<>abc]0",
    ] {
        for value in [0.0, -1.0, 1.0, 1e300, -1e-300, 45292.25] {
            let _ = format(value, code, false);
        }
    }
    assert!(show(1e300, "#,##0").len() < 500);
}

/// A window of 4,096 cells with 1,024-byte codes: one code for every cell, and a code
/// per cell, past the codes a page keeps parsed. Both format in time linear in the
/// code's length; quadratic parsing and formatting took about 30 s each in a debug
/// build. The bounds are generous for a debug build on a loaded machine.
#[test]
fn a_window_of_long_codes_formats_in_linear_time() {
    let one = NumberFormats {
        cell_formats: vec![164],
        custom: [(164, "0".repeat(1024))].into(),
        date1904: false,
    };
    let each = NumberFormats {
        cell_formats: (0..4096).map(|index| 164 + index).collect(),
        custom: (0..4096)
            .map(|index| (164 + index, format!("{}\"{index:04}\"", "0".repeat(1018))))
            .collect(),
        date1904: false,
    };
    for (label, formats, shared, bound) in [("same", one, true, 2.0), ("each", each, false, 6.0)] {
        let started = Instant::now();
        let mut page = formats.page();
        for cell in 0..4096u32 {
            let style = if shared { 0 } else { cell };
            let text = page.display(style, f64::from(cell)).unwrap();
            assert_eq!(text.len(), if shared { 1024 } else { 1022 });
        }
        let elapsed = started.elapsed();
        eprintln!(
            "numfmt_window codes={label} elapsed_ms={}",
            elapsed.as_millis()
        );
        assert!(elapsed.as_secs_f64() < bound, "{label}: {elapsed:?}");
    }
}
