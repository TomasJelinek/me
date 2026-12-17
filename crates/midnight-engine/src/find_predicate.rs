//! Find predicates reuse captured native facts, without panel folder exemptions.
use midnight_core::*;
use midnight_platform_common::{filter::CompiledFilter, filter_expression::CompiledExpression};

pub(super) enum Predicate {
    Name(CompiledFilter),
    Expression(CompiledExpression),
}
impl Predicate {
    pub(super) fn new(request: &FindRequest) -> Result<Self, String> {
        if request.name_mode == FilterMode::Expression {
            CompiledExpression::new(&request.masks, request.name_case_sensitive)
                .map(Self::Expression)
                .map_err(|error| {
                    format!(
                        "{} (bytes {}..{})",
                        error.message, error.span.start, error.span.end
                    )
                })
        } else {
            // Masks typed as plain text find the names that contain them.
            CompiledFilter::for_find(&PanelFilter {
                enabled: true,
                mode: request.name_mode,
                expression: request.masks.clone(),
                case_sensitive: request.name_case_sensitive,
            })
            .map(Self::Name)
        }
    }
    /// Whether a file described by its directory record must be opened before it is
    /// matched. A record's size, time and attributes can lag behind the file's own (a
    /// file still open for writing, a change made through another hard link), and a
    /// file it rejects is never looked at again; a name and a kind are always current.
    /// So a file is opened only when its name and kind leave it a possible match: a
    /// name search, or an expression of names and kinds, opens only matches, to test
    /// their times; an expression that tests sizes, times or attributes opens the files
    /// whose names and kinds it does not already reject. A file that could never match
    /// is neither opened nor reported when it cannot be (a page file, for example).
    pub(super) fn needs_opened_file(&self, entry: &FindEntry, modified_within: bool) -> bool {
        match self {
            Self::Expression(expression) if expression.reads_file_facts() => {
                expression.may_match(&Entry::new(EntryId(0), entry.path.clone(), entry.kind))
            }
            _ => modified_within && self.matches(entry),
        }
    }
    pub(super) fn matches(&self, entry: &FindEntry) -> bool {
        match self {
            Self::Name(filter) => entry
                .path
                .file_name()
                .is_some_and(|name| filter.selects(name)),
            Self::Expression(expression) => {
                let mut native = Entry::new(EntryId(0), entry.path.clone(), entry.kind);
                native.metadata = entry.metadata.clone();
                expression.matches(&native)
            }
        }
    }
}
