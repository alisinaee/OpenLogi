//! `config generic`, `config chord` and `config keyboard`: the generic-mouse
//! switch and its chord, and keyboard triggers. Each command edits the config
//! through the same validated path as `config set`, then reloads the agent.

use clap::Subcommand;
use openlogi_core::config::{KeyTrigger, ParseTriggerError};
use serde_json::{Map, Value, json};

use super::doc::{self, Session};
use super::{Applied, finish_edit};
use crate::cmd::api::ApiError;

/// The generic-mouse switch: bindings for mice OpenLogi does not identify.
#[derive(Debug, Subcommand)]
pub enum GenericCommand {
    /// Turn the generic-mouse bindings on.
    Enable,
    /// Turn the generic-mouse bindings off; no other mouse is remapped.
    Disable,
    /// Show whether the switch is on and what it binds.
    Status,
}

/// Left + right chord bindings for generic mice.
#[derive(Debug, Subcommand)]
pub enum ChordCommand {
    /// Bind a chord to an action. The only chord is `left-right`.
    Set {
        /// Chord name: `left-right`.
        chord: String,
        /// The action, as `bindings set` accepts it.
        action: String,
    },
    /// Remove a chord's binding.
    Clear {
        /// Chord name: `left-right`.
        chord: String,
    },
}

/// Keyboard triggers: a key with Cmd, Ctrl or Alt, mapped to an action.
#[derive(Debug, Subcommand)]
pub enum KeyboardCommand {
    /// List the stored keyboard triggers.
    List,
    /// Bind a trigger, such as `cmd+shift+k`, to an action.
    Set {
        /// Trigger: modifiers and one key, joined by `+`.
        trigger: String,
        /// The action, as `bindings set` accepts it.
        action: String,
    },
    /// Remove a trigger's binding.
    Clear {
        /// Trigger: modifiers and one key, joined by `+`.
        trigger: String,
    },
}

const SWITCH: [&str; 2] = ["generic_mouse", "enabled"];

/// The config key of a chord name, as the config file spells it.
fn chord_key(name: &str) -> Result<&'static str, ApiError> {
    match name.to_ascii_lowercase().replace('-', "_").as_str() {
        "left_right" => Ok("left_right"),
        other => Err(ApiError::new(
            "invalid_value",
            format!("unknown chord {other:?}; the only chord is left-right"),
        )),
    }
}

/// The canonical config key of a keyboard trigger, or the reason it is refused.
fn trigger_key(text: &str) -> Result<String, ApiError> {
    let trigger: KeyTrigger = text
        .parse()
        .map_err(|error: ParseTriggerError| ApiError::new("invalid_value", error.to_string()))?;
    Ok(trigger.to_string())
}

fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

/// Sets `path` to `value`, returning the edited document and its validated config.
fn set_at(
    doc: &Value,
    path: &[String],
    value: &str,
) -> Result<(Value, openlogi_core::config::Config), ApiError> {
    doc::with_value(doc, path, doc::candidates(value))
}

pub(super) fn run_generic(
    session: &mut Session,
    command: &GenericCommand,
) -> Result<Applied, ApiError> {
    match command {
        GenericCommand::Enable => set_switch(session, true),
        GenericCommand::Disable => set_switch(session, false),
        GenericCommand::Status => Ok(status(session)),
    }
}

fn set_switch(session: &mut Session, on: bool) -> Result<Applied, ApiError> {
    let key = path(&SWITCH);
    let (edited, config) = set_at(&session.doc, &key, if on { "true" } else { "false" })?;
    let mut data = Map::new();
    data.insert("enabled".into(), on.into());
    finish_edit(session, &edited, &config, data)
}

fn status(session: &Session) -> Applied {
    let enabled = doc::get(&session.doc, &path(&SWITCH))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let count = |table: &str| {
        doc::get(&session.doc, &path(&["generic_mouse", table]))
            .and_then(Value::as_object)
            .map_or(0, Map::len)
    };
    Applied::read(Map::from_iter([
        ("enabled".to_owned(), json!(enabled)),
        ("bindings".to_owned(), json!(count("bindings"))),
        ("chords".to_owned(), json!(count("chords"))),
    ]))
}

pub(super) fn run_chord(session: &mut Session, command: ChordCommand) -> Result<Applied, ApiError> {
    match command {
        ChordCommand::Set { chord, action } => {
            let key = chord_key(&chord)?;
            let table = path(&["generic_mouse", "chords", key]);
            let (edited, config) = set_at(&session.doc, &table, &action)?;
            let mut data = Map::new();
            data.insert("chord".into(), key.into());
            data.insert(
                "action".into(),
                doc::get(&edited, &table).cloned().unwrap_or(Value::Null),
            );
            finish_edit(session, &edited, &config, data)
        }
        ChordCommand::Clear { chord } => {
            let key = chord_key(&chord)?;
            let table = path(&["generic_mouse", "chords", key]);
            let mut edited = session.doc.clone();
            doc::unset(&mut edited, &table);
            let config = doc::validate(&edited)?;
            let mut data = Map::new();
            data.insert("chord".into(), key.into());
            finish_edit(session, &edited, &config, data)
        }
    }
}

pub(super) fn run_keyboard(
    session: &mut Session,
    command: KeyboardCommand,
) -> Result<Applied, ApiError> {
    match command {
        KeyboardCommand::List => {
            let bindings = doc::get(&session.doc, &path(&["keyboard", "bindings"]))
                .cloned()
                .unwrap_or_else(|| json!({}));
            Ok(Applied::read(Map::from_iter([(
                "bindings".to_owned(),
                bindings,
            )])))
        }
        KeyboardCommand::Set { trigger, action } => {
            let key = trigger_key(&trigger)?;
            let table = vec!["keyboard".to_owned(), "bindings".to_owned(), key.clone()];
            let (edited, config) = set_at(&session.doc, &table, &action)?;
            let mut data = Map::new();
            data.insert("trigger".into(), key.into());
            data.insert(
                "action".into(),
                doc::get(&edited, &table).cloned().unwrap_or(Value::Null),
            );
            finish_edit(session, &edited, &config, data)
        }
        KeyboardCommand::Clear { trigger } => {
            let key = trigger_key(&trigger)?;
            let table = vec!["keyboard".to_owned(), "bindings".to_owned(), key.clone()];
            let mut edited = session.doc.clone();
            doc::unset(&mut edited, &table);
            let config = doc::validate(&edited)?;
            let mut data = Map::new();
            data.insert("trigger".into(), key.into());
            finish_edit(session, &edited, &config, data)
        }
    }
}
