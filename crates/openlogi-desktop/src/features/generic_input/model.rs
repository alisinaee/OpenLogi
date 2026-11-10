//! Pure rules of the "Any mouse" page: how a button row's two pickers become a
//! stored binding, and how a stored binding shows in those pickers. No GPUI here,
//! so the rules are unit-tested directly.

use openlogi_core::binding::{Action, Binding, LongPressBinding};
use openlogi_core::config::{KeyTrigger, ParseTriggerError};

/// The binding a button row stores. The tap picker is required: with no tap
/// action there is no binding, whatever the hold picker says. A hold action
/// turns the binding into a long press (tap = short, hold = long).
#[must_use]
pub(crate) fn binding_from_pickers(tap: Option<&Action>, held: Option<&Action>) -> Option<Binding> {
    let tap = tap?;
    Some(match held {
        Some(held) => Binding::LongPress(LongPressBinding::new(tap.clone(), held.clone())),
        None => Binding::Single(tap.clone()),
    })
}

/// The tap and hold pickers a stored binding shows.
#[must_use]
pub(crate) fn pickers_from_binding(binding: Option<&Binding>) -> (Option<Action>, Option<Action>) {
    match binding {
        None => (None, None),
        Some(Binding::LongPress(long)) => (Some(long.short().clone()), Some(long.long().clone())),
        Some(other) => (Some(other.click_action()), None),
    }
}

/// Parses the shortcut text box. The error text is what the field shows.
///
/// # Errors
///
/// Returns the parser's error when the text is not a trigger a keyboard can
/// send, such as a bare letter.
pub(crate) fn parse_shortcut(text: &str) -> Result<KeyTrigger, ParseTriggerError> {
    text.trim().parse()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_tap_action_means_no_binding_even_with_a_hold() {
        let hold = Action::AppSwitcher;
        assert_eq!(binding_from_pickers(None, None), None);
        assert_eq!(binding_from_pickers(None, Some(&hold)), None);
    }

    #[test]
    fn a_tap_alone_is_a_single_binding() {
        let tap = Action::PreviousDesktop;
        assert_eq!(
            binding_from_pickers(Some(&tap), None),
            Some(Binding::Single(tap))
        );
    }

    #[test]
    fn a_tap_and_a_hold_are_a_long_press() {
        let tap = Action::PreviousDesktop;
        let hold = Action::NextDesktop;
        assert_eq!(
            binding_from_pickers(Some(&tap), Some(&hold)),
            Some(Binding::LongPress(LongPressBinding::new(tap, hold)))
        );
    }

    #[test]
    fn stored_bindings_show_back_in_their_pickers() {
        let tap = Action::PreviousDesktop;
        let hold = Action::NextDesktop;
        let long = Binding::LongPress(LongPressBinding::new(tap.clone(), hold.clone()));
        assert_eq!(
            pickers_from_binding(Some(&long)),
            (Some(tap.clone()), Some(hold))
        );
        let single = Binding::Single(tap.clone());
        assert_eq!(pickers_from_binding(Some(&single)), (Some(tap), None));
        assert_eq!(pickers_from_binding(None), (None, None));
    }

    #[test]
    fn a_bare_letter_is_refused_with_the_parser_message() {
        let error = parse_shortcut("k").expect_err("a bare letter is not a shortcut");
        assert!(error.to_string().contains("cmd"), "{error}");
        parse_shortcut("cmd+shift+k").expect("a modified letter is a shortcut");
    }
}
