//! Recipes: ordinary [`Action`]s built from a few typed fields.
//!
//! A recipe adds no action type. It is the one owner of the quoting needed to
//! put user text inside an AppleScript string or a shell command line.

use super::{Action, KeyCombo, WorkflowStep};

/// How long a recipe waits for an app to come to the front before it presses
/// a key in it.
const FOCUS_DELAY_MILLIS: u64 = 350;

/// Run `command` in a new Terminal window.
#[must_use]
pub fn terminal_command(command: &str) -> Action {
    let script = format!(
        "tell application \"Terminal\"\nactivate\ndo script {}\nend tell",
        applescript_string(command)
    );
    Action::RunAppleScript(script)
}

/// Run the Apple Shortcut named `name`.
#[must_use]
pub fn apple_shortcut(name: &str) -> Action {
    Action::RunShellCommand(format!("/usr/bin/shortcuts run {}", sh_single_quoted(name)))
}

/// Bring the app `bundle_id` to the front, then press `combo` in it.
#[must_use]
pub fn shortcut_in_app(bundle_id: &str, combo: KeyCombo) -> Action {
    Action::Workflow(vec![
        WorkflowStep::RunShellCommand(format!("/usr/bin/open -b {}", sh_single_quoted(bundle_id))),
        WorkflowStep::Delay {
            millis: FOCUS_DELAY_MILLIS,
        },
        WorkflowStep::PressKey(combo),
    ])
}

/// `text` as an AppleScript string literal: `\` and `"` are escaped.
fn applescript_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        if matches!(ch, '\\' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// `text` as one POSIX shell word: single-quoted, each `'` written as `'\''`.
fn sh_single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applescript_string_escapes_backslash_and_quote() {
        assert_eq!(applescript_string(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(applescript_string("$HOME 'x'"), "\"$HOME 'x'\"");
    }

    #[test]
    fn sh_single_quoted_escapes_single_quotes() {
        assert_eq!(sh_single_quoted("it's"), r"'it'\''s'");
        assert_eq!(sh_single_quoted(r#"$HOME "x" \"#), r#"'$HOME "x" \'"#);
    }

    #[test]
    fn terminal_command_round_trips_hostile_text() {
        let Action::RunAppleScript(script) = terminal_command(r#"echo "a" 'b' \ $HOME"#) else {
            panic!("expected an AppleScript action");
        };
        assert_eq!(
            script,
            "tell application \"Terminal\"\nactivate\ndo script \
             \"echo \\\"a\\\" 'b' \\\\ $HOME\"\nend tell"
        );
    }

    #[test]
    fn terminal_command_plain() {
        assert_eq!(
            terminal_command("forti1"),
            Action::RunAppleScript(
                "tell application \"Terminal\"\nactivate\ndo script \"forti1\"\nend tell".into()
            )
        );
    }

    #[test]
    fn apple_shortcut_quotes_the_name() {
        assert_eq!(
            apple_shortcut("vpn0"),
            Action::RunShellCommand("/usr/bin/shortcuts run 'vpn0'".into())
        );
        assert_eq!(
            apple_shortcut("Bob's $HOME"),
            Action::RunShellCommand(r"/usr/bin/shortcuts run 'Bob'\''s $HOME'".into())
        );
    }

    #[test]
    fn shortcut_in_app_opens_waits_then_presses() {
        let combo: KeyCombo = "Cmd+T".parse().expect("valid chord");
        assert_eq!(
            shortcut_in_app("company.thebrowser.Browser", combo.clone()),
            Action::Workflow(vec![
                WorkflowStep::RunShellCommand(
                    "/usr/bin/open -b 'company.thebrowser.Browser'".into()
                ),
                WorkflowStep::Delay { millis: 350 },
                WorkflowStep::PressKey(combo),
            ])
        );
    }
}
