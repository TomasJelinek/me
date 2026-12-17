use super::*;

#[test]
fn unicode_runs_check_cancellation_before_emitting_the_whole_run() {
    use std::cell::Cell;
    for (language, prefix) in [
        (Language::Cpp, "\""),
        (Language::Cpp, "R\"("),
        (Language::Rust, "r#\""),
        (Language::Cpp, "/* "),
    ] {
        let text = format!("{prefix}{}", "é".repeat(20_000));
        let calls = Cell::new(0);
        let mut state = State::default();
        let mut styles = Styles::new(0..text.len(), false);
        let result = stream(&text, language, &mut state, &mut styles, false, || {
            calls.set(calls.get() + 1);
            calls.get() >= 4
        });
        assert!(result.is_none(), "{language:?} {prefix}");
        assert_eq!(state, State::default(), "cancel must not commit");
        assert!(
            styles.finish().0.iter().all(|s| s.end <= 128),
            "{language:?} {prefix}: entire Unicode run emitted before cancellation"
        );
    }
}

fn incremental(text: &str, language: Language, chunks: Vec<&str>) -> (Vec<Span>, State) {
    let mut state = State::default();
    let mut styles = Styles::new(0..text.len(), false);
    let mut pending = String::new();
    let mut offset = 0;
    for chunk in chunks {
        pending.push_str(chunk);
        styles.origin(offset);
        let consumed = stream(&pending, language, &mut state, &mut styles, false, || false)
            .expect("bounded stream");
        assert!(pending.is_char_boundary(consumed));
        assert!(consumed <= pending.len());
        pending.drain(..consumed);
        offset += consumed;
        assert!(
            pending.len() <= 128,
            "bounded ambiguous suffix, no token buffer"
        );
    }
    styles.origin(offset);
    assert_eq!(
        stream(&pending, language, &mut state, &mut styles, true, || false),
        Some(pending.len())
    );
    (styles.finish().0, state)
}

#[test]
fn generic_stream_matches_complete_scan_at_every_scalar_boundary() {
    let cases = [
        (
            Language::Cpp,
            "/* é */ int x = 123.45e+6; // comment\nreturn R\"tag(a \" /*\nraw)tag\";\n",
        ),
        (
            Language::Rust,
            "/* outer /* inner */ é */ let s=r###\"raw\n\"## no\n\"###;\n",
        ),
        (
            Language::Python,
            "def f(): # comment\n value = \"\"\"hello\nworld\"\"\"\n return 42\n",
        ),
        (Language::Shell, "if true; # comment\necho 'hello'\n"),
        (
            Language::Sql,
            "SELECT 42 FROM table; -- comment\nWHERE id = 1\n",
        ),
        (
            Language::Batch,
            "@echo off\r\nREM comment\r\necho OK & rem second\r\n",
        ),
    ];
    for (language, text) in cases {
        let mut expected_state = State::default();
        let expected = highlight(text, language, &mut expected_state, || false)
            .unwrap()
            .spans;
        for split in (0..=text.len()).filter(|at| text.is_char_boundary(*at)) {
            let (actual, _) = incremental(text, language, vec![&text[..split], &text[split..]]);
            assert_eq!(actual, expected, "{language:?} split {split}");
        }
        let chunks = text
            .char_indices()
            .map(|(at, ch)| &text[at..at + ch.len_utf8()])
            .collect();
        assert_eq!(
            incremental(text, language, chunks).0,
            expected,
            "{language:?} scalar turns"
        );
    }
}

#[test]
fn generic_giant_identifier_and_line_comment_do_not_buffer_the_line() {
    for (text, role) in [
        (format!("{}\nreturn 7;\n", "a".repeat(131072)), STYLE_PLAIN),
        (
            format!("//{}\nreturn 7;\n", "a".repeat(131072)),
            STYLE_COMMENT,
        ),
    ] {
        let mut state = State::default();
        let mut offset = 0;
        let mut styles = Styles::new(0..text.len(), false);
        let mut pending = String::new();
        for chunk in text.as_bytes().chunks(4096) {
            pending.push_str(std::str::from_utf8(chunk).unwrap());
            styles.origin(offset);
            let consumed = stream(
                &pending,
                Language::Cpp,
                &mut state,
                &mut styles,
                false,
                || false,
            )
            .unwrap();
            offset += consumed;
            pending.drain(..consumed);
            assert!(pending.len() <= 128);
        }
        styles.origin(offset);
        assert_eq!(
            stream(
                &pending,
                Language::Cpp,
                &mut state,
                &mut styles,
                true,
                || false
            ),
            Some(pending.len())
        );
        let spans = styles.finish().0;
        let at = text.find("return").unwrap() as u32;
        assert!(
            spans
                .iter()
                .any(|s| s.start == at && s.role == STYLE_KEYWORD)
        );
        if role == STYLE_COMMENT {
            assert_eq!(spans[0].role, STYLE_COMMENT);
            assert_eq!(spans[0].end, 131074);
        } else {
            assert!(!spans.iter().any(|s| s.start < at));
        }
    }
}

/// Source preparation lexes one line per turn and retries a turn that consumed nothing
/// only once (`preparation::consume`), so a line that ends in a line break must always
/// make progress, whatever ambiguous construct it ends inside.
#[test]
fn every_lexer_consumes_a_non_final_chunk_that_ends_a_line() {
    use Language::*;
    let languages = [
        Rust,
        C,
        Cpp,
        JavaScript,
        TypeScript,
        Python,
        Shell,
        Batch,
        Json,
        Toml,
        Java,
        CSharp,
        Go,
        Swift,
        Kotlin,
        Ruby,
        Sql,
        Yaml,
        Xml,
        Lua,
        Usda,
        Css,
        Makefile,
        Csv,
        CsvSemicolon,
        Tsv,
    ];
    let pieces = [
        "/",
        "*",
        "/*",
        "*/",
        "\"",
        "'",
        "'''",
        "\"\"\"",
        "`",
        "\\",
        "#",
        "--",
        "--[[",
        "]]",
        "[[",
        "[=[",
        "]=]",
        "<",
        "<!--",
        "-->",
        "<![CDATA[",
        "]]>",
        "<?",
        "?>",
        "</",
        ">",
        ":",
        "::",
        "- ",
        "? ",
        "|",
        ">-",
        "$",
        "$(",
        "${",
        ")",
        "}",
        "{",
        "(",
        "define x",
        "endef",
        "rem",
        "@",
        "@$",
        "R\"(",
        "R\"x(",
        ")x\"",
        "r#\"",
        "\"#",
        "u8R\"",
        "a",
        "1",
        "0x",
        "1e",
        ".",
        ",",
        ";",
        "\t",
        " ",
        "\r",
        "é",
        "=",
        "==",
        "@\"",
        "%",
        "&",
        "@@",
        "{{",
        "}}",
        "!",
        "#!",
        "'''a",
        "\"\"\"a",
        "x:",
        "  ",
        "- a",
        "key: |",
        "  b",
    ];
    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    for _ in 0..3000 {
        let mut text = String::new();
        for _ in 0..(next() % 40) {
            let piece = pieces[next() % pieces.len()];
            text.push_str(piece);
            if next() % 4 == 0 {
                text.push(if next() % 3 == 0 { '\r' } else { '\n' });
                if text.ends_with('\r') {
                    text.push('\n');
                }
            }
        }
        for language in languages {
            let mut state = State::default();
            let mut styles = Styles::new(0..text.len(), false);
            let mut at = 0;
            let mut guard = 0;
            while at < text.len() {
                guard += 1;
                assert!(guard < 100_000);
                let end = text[at..].find('\n').map_or(text.len(), |n| at + n + 1);
                let final_chunk = end == text.len();
                styles.origin(at);
                let consumed = stream(
                    &text[at..end],
                    language,
                    &mut state,
                    &mut styles,
                    final_chunk,
                    || false,
                )
                .expect("bounded");
                if consumed == 0 {
                    assert!(
                        end == text.len(),
                        "{language:?} stalled on {:?} in {text:?}",
                        &text[at..end]
                    );
                    break;
                }
                at += consumed;
            }
        }
    }
}
