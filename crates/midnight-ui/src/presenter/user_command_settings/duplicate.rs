//! The name of a duplicated Custom Command, without persistence or UI work.
use midnight_core::UserCommand;

/// The longest command name `UserCommand::validate` accepts, in bytes.
const MAX_NAME_BYTES: usize = 512;

/// The name for a copy of `name` that no command in `commands` has: `<name> (copy)`, then
/// `<name> (copy 2)`, `<name> (copy 3)` and so on. A name that is already a copy's keeps
/// its base, so a copy of `Build (copy)` is `Build (copy 2)`, not `Build (copy) (copy)`.
/// The base is shortened, never split inside a character, where the name would otherwise
/// exceed the limit of 512 bytes.
pub(super) fn copy_name(name: &str, commands: &[UserCommand]) -> String {
    let base = copy_base(name);
    // At most 128 commands exist, so one of the first 129 candidates is free.
    let mut candidate = String::new();
    for number in 1..=commands.len() + 1 {
        let suffix = if number == 1 {
            " (copy)".to_owned()
        } else {
            format!(" (copy {number})")
        };
        candidate = format!("{}{suffix}", fitted(base, MAX_NAME_BYTES - suffix.len()));
        if !commands.iter().any(|command| command.name == candidate) {
            break;
        }
    }
    candidate
}

/// `name` without a trailing ` (copy)` or ` (copy N)`, when something is left before it.
fn copy_base(name: &str) -> &str {
    let Some(rest) = name.strip_suffix(')') else {
        return name;
    };
    let Some((base, marker)) = rest.rsplit_once(" (copy") else {
        return name;
    };
    let numbered = marker
        .strip_prefix(' ')
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
    if (marker.is_empty() || numbered) && !base.trim().is_empty() {
        base
    } else {
        name
    }
}

/// The longest prefix of `text` of at most `limit` bytes that ends on a character boundary.
fn fitted(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use midnight_core::{UserCommandId, UserCommandInvocation, UserCommandLaunch};

    fn named(names: &[&str]) -> Vec<UserCommand> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| UserCommand {
                id: UserCommandId::new(format!("custom-{index}")).unwrap(),
                name: (*name).into(),
                enabled: true,
                toolbar_label: None,
                icon: None,
                working_directory: String::new(),
                launch: UserCommandLaunch::Single,
                invocation: UserCommandInvocation::Separator,
                output: Default::default(),
            })
            .collect()
    }

    #[test]
    fn first_copy_is_marked_and_later_copies_are_numbered() {
        let commands = named(&["Build 文档"]);
        assert_eq!(copy_name("Build 文档", &commands), "Build 文档 (copy)");
        let commands = named(&["Build", "Build (copy)"]);
        assert_eq!(copy_name("Build", &commands), "Build (copy 2)");
        let commands = named(&["Build", "Build (copy)", "Build (copy 2)"]);
        assert_eq!(copy_name("Build", &commands), "Build (copy 3)");
    }

    #[test]
    fn a_copy_of_a_copy_keeps_the_original_base() {
        let commands = named(&["Build", "Build (copy)"]);
        assert_eq!(copy_name("Build (copy)", &commands), "Build (copy 2)");
        let commands = named(&["Build (copy 7)"]);
        assert_eq!(copy_name("Build (copy 7)", &commands), "Build (copy)");
    }

    #[test]
    fn names_that_only_resemble_a_copy_keep_their_text() {
        for name in [
            "(copy)",
            " (copy)",
            "Build (copy x)",
            "Build (copy 2",
            "Build (copyright)",
        ] {
            let commands = named(&[name]);
            assert!(
                copy_name(name, &commands).starts_with(name),
                "{name:?} became {:?}",
                copy_name(name, &commands)
            );
        }
    }

    #[test]
    fn a_long_name_is_shortened_on_a_character_boundary_within_the_limit() {
        let name = "文".repeat(MAX_NAME_BYTES / 3);
        let commands = named(&[&name]);
        let copy = copy_name(&name, &commands);
        assert!(copy.len() <= MAX_NAME_BYTES, "{} bytes", copy.len());
        assert!(copy.ends_with("文 (copy)"));
        let mut commands = commands;
        commands.extend(named(&[&copy]));
        let second = copy_name(&name, &commands);
        assert!(second.len() <= MAX_NAME_BYTES && second.ends_with("文 (copy 2)"));
    }
}
