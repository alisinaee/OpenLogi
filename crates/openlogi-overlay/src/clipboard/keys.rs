//! What each key does in the clipboard panel. GPUI reports the Latin key of a
//! position in `key` on layouts without Latin letters, so the letter shortcuts
//! work on the Persian layout too, and `key_char` holds what it types.

use gpui::Keystroke;

/// What a key asks the panel to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Key {
    /// Move the selection by this many rows.
    Move(isize),
    /// Move the selection by this many pages.
    Page(isize),
    First,
    Last,
    /// Copy the selected item, and paste it when that setting is on.
    Choose,
    /// Paste the selected item.
    Paste {
        plain: bool,
    },
    /// Choose the row at this index.
    ChooseNth(usize),
    /// Paste the row at this index.
    PasteNth(usize),
    /// Choose the item pinned under this letter.
    ChoosePin(char),
    TogglePin,
    Delete,
    ClearUnpinned,
    ClearAll,
    OpenSettings,
    Escape,
    TogglePreview,
    /// Remove the last character of the text being typed.
    Erase,
    /// Remove all of it.
    EraseAll,
    Type(String),
}

/// What `stroke` does. `typing_empty` says the text being typed is empty, when
/// Space shows the preview instead of typing.
pub(super) fn key(stroke: &Keystroke, typing_empty: bool) -> Option<Key> {
    let mods = stroke.modifiers;
    let (cmd, alt, shift) = (mods.platform, mods.alt, mods.shift);
    let digit = || {
        stroke
            .key
            .parse::<usize>()
            .ok()
            .filter(|digit| (1..=9).contains(digit))
            .map(|digit| digit - 1)
    };
    Some(match stroke.key.as_str() {
        "up" => Key::Move(-1),
        "down" => Key::Move(1),
        "home" => Key::First,
        "end" => Key::Last,
        "pageup" => Key::Page(-1),
        "pagedown" => Key::Page(1),
        "escape" => Key::Escape,
        "enter" if alt => Key::Paste { plain: shift },
        "enter" => Key::Choose,
        "backspace" | "delete" if cmd && alt && shift => Key::ClearAll,
        "backspace" | "delete" if cmd && alt => Key::ClearUnpinned,
        "backspace" | "delete" if alt => Key::Delete,
        "backspace" if cmd => Key::EraseAll,
        "backspace" => Key::Erase,
        "," if cmd => Key::OpenSettings,
        "p" if alt && !cmd => Key::TogglePin,
        "space" if typing_empty && !cmd && !alt => Key::TogglePreview,
        _ if cmd && !alt => match digit() {
            Some(row) => Key::ChooseNth(row),
            None => Key::ChoosePin(single(&stroke.key)?),
        },
        _ if alt && !cmd && digit().is_some() => Key::PasteNth(digit()?),
        _ if cmd || mods.control || mods.function => return None,
        _ => Key::Type(
            stroke
                .key_char
                .clone()
                .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))?,
        ),
    })
}

/// The only character of `text`.
fn single(text: &str) -> Option<char> {
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(source: &'static str, typed: Option<&str>) -> Option<Key> {
        let mut stroke = Keystroke::parse(source).expect("a keystroke");
        stroke.key_char = typed.map(str::to_owned);
        key(&stroke, false)
    }

    #[test]
    fn every_panel_key_has_its_command() {
        for (source, expected) in [
            ("up", Key::Move(-1)),
            ("down", Key::Move(1)),
            ("home", Key::First),
            ("end", Key::Last),
            ("pageup", Key::Page(-1)),
            ("pagedown", Key::Page(1)),
            ("enter", Key::Choose),
            ("alt-enter", Key::Paste { plain: false }),
            ("alt-shift-enter", Key::Paste { plain: true }),
            ("cmd-1", Key::ChooseNth(0)),
            ("cmd-9", Key::ChooseNth(8)),
            ("alt-1", Key::PasteNth(0)),
            ("alt-9", Key::PasteNth(8)),
            ("alt-p", Key::TogglePin),
            ("alt-backspace", Key::Delete),
            ("cmd-alt-backspace", Key::ClearUnpinned),
            ("cmd-alt-shift-backspace", Key::ClearAll),
            ("cmd-,", Key::OpenSettings),
            ("escape", Key::Escape),
            ("backspace", Key::Erase),
            ("cmd-backspace", Key::EraseAll),
            ("cmd-b", Key::ChoosePin('b')),
        ] {
            assert_eq!(press(source, None), Some(expected), "{source}");
        }
    }

    #[test]
    fn a_persian_layout_types_its_letters_and_keeps_the_shortcuts() {
        assert_eq!(press("p", Some("ح")), Some(Key::Type("ح".to_owned())));
        assert_eq!(press("alt-p", Some("π")), Some(Key::TogglePin));
    }

    #[test]
    fn space_previews_until_something_is_typed() {
        let mut space = Keystroke::parse("space").expect("a keystroke");
        space.key_char = Some(" ".to_owned());
        assert_eq!(key(&space, true), Some(Key::TogglePreview));
        assert_eq!(key(&space, false), Some(Key::Type(" ".to_owned())));
    }

    #[test]
    fn control_chords_type_nothing() {
        assert_eq!(press("ctrl-a", Some("a")), None);
        assert_eq!(press("f5", None), None);
    }
}
