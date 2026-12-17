//! Canonicalize SDK input without deriving physical digits from keyboard text.
use i_slint_core::input::KeyEvent;
use midnight_core::ShortcutChord;
use slint::platform::Key;

/// Escape remains a dedicated close action for auxiliary windows regardless of shortcut overrides.
pub fn escape_pressed(event: &KeyEvent) -> bool {
    event.text == slint::SharedString::from(Key::Escape)
}

/// Slint's codes for keys other than characters lie in the private-use range that Unicode
/// leaves to function keys. Those without a shortcut name below (Menu, Pause, Scroll
/// Lock, Print Screen, Stop, Back) are no shortcut: captured, one would be stored and
/// shown as an unprintable character.
const FUNCTION_KEYS: std::ops::RangeInclusive<char> = '\u{F700}'..='\u{F8FF}';

/// The shortcut chord of a key press; `None` for a key that has no shortcut name.
pub fn chord(event: &KeyEvent) -> Option<ShortcutChord> {
    let mut chars = event.text.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let named = [
        (Key::Return, "Enter"),
        (Key::Escape, "Escape"),
        (Key::Tab, "Tab"),
        (Key::Backspace, "Backspace"),
        (Key::Delete, "Delete"),
        (Key::Insert, "Insert"),
        (Key::Home, "Home"),
        (Key::End, "End"),
        (Key::PageUp, "PageUp"),
        (Key::PageDown, "PageDown"),
        (Key::UpArrow, "Up"),
        (Key::DownArrow, "Down"),
        (Key::LeftArrow, "Left"),
        (Key::RightArrow, "Right"),
        (Key::Space, "Space"),
    ]
    .into_iter()
    .find_map(|(key, name)| (char::from(key) == first).then_some(name));
    let functions = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
        Key::F13,
        Key::F14,
        Key::F15,
        Key::F16,
        Key::F17,
        Key::F18,
        Key::F19,
        Key::F20,
        Key::F21,
        Key::F22,
        Key::F23,
        Key::F24,
    ];
    let key = if let Some(named) = named {
        named.to_owned()
    } else if let Some(index) = functions
        .into_iter()
        .position(|key| char::from(key) == first)
    {
        format!("F{}", index + 1)
    } else if first == '+' {
        "Plus".into()
    } else if FUNCTION_KEYS.contains(&first) {
        return None;
    } else {
        first.to_string()
    };
    let mut chord = ShortcutChord::parse(&key).ok()?;
    chord.control = event.modifiers.control;
    chord.alt = event.modifiers.alt;
    chord.shift = event.modifiers.shift;
    chord.meta = event.modifiers.meta;
    Some(chord)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(key: impl Into<slint::SharedString>, control: bool) -> KeyEvent {
        let mut event = KeyEvent::default();
        event.text = key.into();
        event.modifiers.control = control;
        event
    }

    #[test]
    fn function_keys_without_a_shortcut_name_are_no_chord() {
        for key in [
            Key::Menu,
            Key::Pause,
            Key::ScrollLock,
            Key::SysReq,
            Key::Stop,
            Key::Back,
        ] {
            assert_eq!(chord(&pressed(key, false)), None, "{key:?}");
            assert_eq!(chord(&pressed(key, true)), None, "Ctrl+{key:?}");
        }
        // Named keys of the same range, and ordinary characters, still are.
        let display = |key: slint::SharedString| chord(&pressed(key, true)).unwrap().display();
        assert_eq!(display(Key::F24.into()), "Ctrl+F24");
        assert_eq!(display(Key::PageDown.into()), "Ctrl+PageDown");
        assert_eq!(display(Key::UpArrow.into()), "Ctrl+Up");
        assert_eq!(display("é".into()), "Ctrl+é");
    }
}
