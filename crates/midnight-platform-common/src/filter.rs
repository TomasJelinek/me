//! Bounded worker-side panel/name filter compilation; names are never converted lossily.
use midnight_core::{
    Entry, EntryKind, FilterDiagnostic, FilterDiagnosticKind, FilterMasks, FilterMode,
    MaskSelectionPreferences, PanelFilter,
};
use regex::{Regex, RegexBuilder};
use std::ffi::OsStr;

pub(crate) const REGEX_BYTES: usize = 2 * 1024 * 1024;

/// Why Select or Deselect by mask refuses a mask whose matcher would exceed the
/// selection workers' budget.
pub const MASK_TOO_LARGE: &str =
    "This mask is too large to match names with. Use fewer ? wildcards or shorter masks.";

/// Check whether the selection dialog can apply and remember its pattern.
/// Compilation uses the selection workers' matching budgets. Call on a worker.
pub fn validate_selection_pattern(choices: &MaskSelectionPreferences) -> Result<(), String> {
    choices.validate_pattern().map_err(str::to_owned)?;
    let filter = choices.filter();
    if filter.mode != FilterMode::Masks {
        return CompiledPanelFilter::new(&filter)
            .map(|_| ())
            .map_err(|diagnostic| diagnostic.message);
    }
    match FilterPlan::new(&filter)?.compile(REGEX_BYTES) {
        Ok(_) => Ok(()),
        Err(PatternError::TooLarge(_)) => Err(MASK_TOO_LARGE.into()),
        Err(PatternError::Invalid(message)) => Err(message),
    }
}

#[derive(Debug)]
pub struct CompiledFilter {
    include: Option<Regex>,
    exclude: Option<Regex>,
}

impl CompiledFilter {
    pub fn new(filter: &PanelFilter) -> Result<Self, String> {
        FilterPlan::new(filter)?
            .compile(REGEX_BYTES)
            .map_err(String::from)
    }

    /// Find's name matcher: `new`, except that in Masks mode a mask typed as plain text
    /// (no `*`, `?` or `.`) takes every name containing it
    /// (`FilterMasks::containing_plain_text`).
    pub fn for_find(filter: &PanelFilter) -> Result<Self, String> {
        FilterPlan::parse(filter, true)?
            .compile(REGEX_BYTES)
            .map_err(String::from)
    }

    /// Whether Select or Deselect by mask, or Find by name, takes `name`. A name that is
    /// not valid Unicode is matched as its lossy text (each invalid byte sequence becomes
    /// U+FFFD), so `*.txt` takes `report\u{FFFD}.txt` and other masks do not take it, where
    /// `matches` keeps every such name visible in a panel filter.
    pub fn selects(&self, name: &OsStr) -> bool {
        (self.include.is_none() && self.exclude.is_none())
            || self.matches_text(&name.to_string_lossy())
    }

    /// Invalid Unicode names remain visible. Their raw identity is never replaced.
    pub fn matches(&self, name: &OsStr) -> bool {
        name.to_str().is_none_or(|name| self.matches_text(name))
    }

    fn matches_text(&self, name: &str) -> bool {
        self.include
            .as_ref()
            .is_none_or(|regex| regex.is_match(name))
            && !self
                .exclude
                .as_ref()
                .is_some_and(|regex| regex.is_match(name))
    }
}

/// Why a prepared pattern did not compile into a matcher.
pub(crate) enum PatternError {
    /// An invalid pattern (or engine budget); the message says why.
    Invalid(String),
    /// A valid pattern whose matcher would exceed its byte budget.
    TooLarge(String),
}

impl From<PatternError> for String {
    fn from(error: PatternError) -> Self {
        match error {
            PatternError::Invalid(message) | PatternError::TooLarge(message) => message,
        }
    }
}

/// Bounded pattern preparation shared by ordinary filters and comparator budget planning.
/// Preparation parses the existing mask grammar without constructing any regex engine.
pub(crate) struct FilterPlan {
    include: Option<String>,
    exclude: Option<String>,
    case_sensitive: bool,
    dot_matches_new_line: bool,
}

impl FilterPlan {
    pub(crate) fn new(filter: &PanelFilter) -> Result<Self, String> {
        Self::parse(filter, false)
    }

    /// `plain_text_contains`: Find's rule for masks without wildcards or a dot.
    fn parse(filter: &PanelFilter, plain_text_contains: bool) -> Result<Self, String> {
        filter.validate_bounds().map_err(str::to_owned)?;
        if filter.mode == FilterMode::Expression {
            return Err("Metadata expressions require entry metadata; filename filters support Masks or Regex.".into());
        }
        if !filter.enabled {
            return Ok(Self {
                include: None,
                exclude: None,
                case_sensitive: filter.case_sensitive,
                dot_matches_new_line: filter.mode == FilterMode::Masks,
            });
        }
        let (include, exclude) = match filter.mode {
            FilterMode::Regex => (Some(filter.expression.clone()), None),
            FilterMode::Masks => masks(&filter.expression, plain_text_contains)?,
            FilterMode::Expression => {
                return Err("Metadata expressions require entry metadata.".into());
            }
        };
        Ok(Self {
            include,
            exclude,
            case_sensitive: filter.case_sensitive,
            dot_matches_new_line: filter.mode == FilterMode::Masks,
        })
    }

    pub(crate) fn engine_count(&self) -> usize {
        usize::from(self.include.is_some()) + usize::from(self.exclude.is_some())
    }

    /// Each retained engine receives this program ceiling AND this DFA ceiling.
    /// The caller accounts for both before constructing engines. Ordinary filters keep 2 MiB.
    pub(crate) fn compile(self, engine_bytes: usize) -> Result<CompiledFilter, PatternError> {
        if engine_bytes == 0 || engine_bytes > REGEX_BYTES {
            return Err(PatternError::Invalid(
                "Filename matcher engine budget must be between 1 byte and 2 MiB.".into(),
            ));
        }
        let compile = |pattern: &str| {
            RegexBuilder::new(pattern)
                .case_insensitive(!self.case_sensitive)
                .dot_matches_new_line(self.dot_matches_new_line)
                .size_limit(engine_bytes)
                .dfa_size_limit(engine_bytes)
                .nest_limit(64)
                .build()
                .map_err(|error| match error {
                    regex::Error::CompiledTooBig(_) => PatternError::TooLarge(error.to_string()),
                    _ => PatternError::Invalid(error.to_string()),
                })
        };
        Ok(CompiledFilter {
            include: self.include.as_deref().map(compile).transpose()?,
            exclude: self.exclude.as_deref().map(compile).transpose()?,
        })
    }
}

/// Panel filtering receives complete captured entries; legacy modes keep folders visible.
pub struct CompiledPanelFilter(PanelMatcher);

enum PanelMatcher {
    Disabled,
    Name(CompiledFilter),
    Expression(crate::filter_expression::CompiledExpression),
}

impl CompiledPanelFilter {
    pub fn new(filter: &PanelFilter) -> Result<Self, FilterDiagnostic> {
        filter.validate_bounds().map_err(|message| {
            FilterDiagnostic::new(
                0..filter.expression.len(),
                FilterDiagnosticKind::Limit,
                message,
            )
        })?;
        if filter.mode == FilterMode::Expression {
            // Accepted expression drafts are always typed, even when disabled.
            let expression = crate::filter_expression::CompiledExpression::new(
                &filter.expression,
                filter.case_sensitive,
            )?;
            return Ok(Self(if filter.enabled {
                PanelMatcher::Expression(expression)
            } else {
                PanelMatcher::Disabled
            }));
        }
        CompiledFilter::new(filter)
            .map(|names| Self(PanelMatcher::Name(names)))
            .map_err(|message| {
                FilterDiagnostic::new(
                    0..filter.expression.len(),
                    FilterDiagnosticKind::Pattern,
                    message,
                )
            })
    }
    /// Match a selectable entry, including eligible folders, against this pattern.
    pub fn selects_entry(&self, entry: &Entry) -> bool {
        match &self.0 {
            PanelMatcher::Disabled => true,
            PanelMatcher::Name(names) => names.selects(&entry.name),
            PanelMatcher::Expression(expression) => expression.matches(entry),
        }
    }

    /// Match a native path name when the pattern needs no entry metadata.
    pub fn selects_name(&self, name: &OsStr) -> bool {
        match &self.0 {
            PanelMatcher::Disabled => true,
            PanelMatcher::Name(names) => names.selects(name),
            PanelMatcher::Expression(_) => false,
        }
    }

    pub fn matches_entry(&self, entry: &Entry) -> bool {
        match &self.0 {
            PanelMatcher::Disabled => true,
            PanelMatcher::Name(names) => {
                matches!(entry.kind, EntryKind::Directory | EntryKind::DirectoryLink)
                    || names.matches(&entry.name)
            }
            PanelMatcher::Expression(expression) => expression.matches(entry),
        }
    }
}

/// The include and exclude regexes of a Masks expression. The grammar is
/// `FilterMasks`, which the Select by mask dialog checks too; without include
/// masks every name is included. `plain_text_contains` applies Find's rule
/// (`FilterMasks::containing_plain_text`).
fn masks(
    expression: &str,
    plain_text_contains: bool,
) -> Result<(Option<String>, Option<String>), String> {
    let mut masks = FilterMasks::parse(expression).map_err(|error| error.message().to_owned())?;
    if plain_text_contains {
        masks = masks.containing_plain_text();
    }
    let group = |list: &[String]| {
        let mut alternatives: Vec<String> =
            list.iter().map(String::as_str).map(mask_regex).collect();
        if alternatives.is_empty() {
            alternatives.push(".*".into());
        }
        // Find searches the entire name for a match. Where every alternative
        // accepts any prefix or suffix, the search itself already supplies it.
        // Leave the literal visible to the regex engine's substring prefilter.
        let mut start = r"\A";
        let mut end = r"\z";
        if plain_text_contains {
            if alternatives.iter().all(|pattern| pattern.starts_with(".*")) {
                start = "";
                for pattern in &mut alternatives {
                    pattern.drain(..2);
                }
            }
            if alternatives.iter().all(|pattern| pattern.ends_with(".*")) {
                end = "";
                for pattern in &mut alternatives {
                    pattern.truncate(pattern.len() - 2);
                }
            }
        }
        format!("{start}(?:{}){end}", alternatives.join("|"))
    };
    // An unrestricted Find needs no include engine or Unicode conversion.
    let all_names = plain_text_contains
        && (masks.include.is_empty()
            || matches!(masks.include.as_slice(), [only] if only == "*" || only == "*.*"));
    Ok((
        (!all_names).then(|| group(&masks.include)),
        (!masks.exclude.is_empty()).then(|| group(&masks.exclude)),
    ))
}

/// `*` is any text and `?` one character; `*.*` is every name, extensionless too.
fn mask_regex(mask: &str) -> String {
    if mask == "*.*" {
        return ".*".into();
    }
    let mut regex = String::new();
    // A run of wildcards with k `?` and any `*` matches exactly the texts of at least k
    // characters, so it compiles as k single characters and at most one `.*`: equal
    // matching, and a long run of `*` stays one repetition within the size limit.
    let (mut singles, mut any) = (0usize, false);
    let flush = |regex: &mut String, singles: &mut usize, any: &mut bool| {
        regex.extend(std::iter::repeat_n('.', *singles));
        if *any {
            regex.push_str(".*");
        }
        (*singles, *any) = (0, false);
    };
    for ch in mask.chars() {
        match ch {
            '*' => any = true,
            '?' => singles += 1,
            _ => {
                flush(&mut regex, &mut singles, &mut any);
                regex.push_str(&regex::escape(&ch.to_string()));
            }
        }
    }
    flush(&mut regex, &mut singles, &mut any);
    regex
}
