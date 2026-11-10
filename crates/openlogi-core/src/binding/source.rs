//! Which binding set an input source uses. The single owner of that decision:
//! nothing else compares vendor ids or the trackpad signal to decide it.

/// Apple's USB vendor id (`0x05AC`).
const APPLE_VENDOR_ID: u32 = 0x05AC;
/// Apple's legacy Bluetooth vendor id (`0x004C`).
const APPLE_BLUETOOTH_VENDOR_ID: u32 = 0x004C;

/// What a pointer event's physical source is, for the purpose of choosing bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceClass {
    /// A Logitech pointing device: the selected device's bindings (today's path).
    Logitech,
    /// Any other real mouse: the generic bindings, when enabled.
    Generic,
    /// Trackpads, Apple pointing devices, unknown sources: never remapped.
    Untouchable,
}

/// The facts about a source the classifier reads. The hook fills them from the
/// native event; nothing here touches the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SourceFacts {
    /// USB/Bluetooth vendor id when the platform exposes it.
    pub vendor_id: Option<u32>,
    /// Whether the product name identifies a Logitech device.
    pub logitech_name: bool,
    /// Whether the source looks like a trackpad or touchpad.
    pub trackpad_like: bool,
}

/// What to do with an event that carries no source information at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnattributedPolicy {
    /// macOS uses one global tap, so an unattributed event must never be
    /// remapped.
    FailClosed,
    /// Linux and Windows attach only to chosen devices upstream, so an
    /// unattributed event keeps the Logitech path it has always taken.
    Legacy,
}

/// Classifies a pointer event's source.
///
/// `None` means the platform gave no source information; `policy` decides
/// what that means on the current OS.
#[must_use]
pub fn classify_source(source: Option<SourceFacts>, policy: UnattributedPolicy) -> SourceClass {
    let Some(facts) = source else {
        return match policy {
            UnattributedPolicy::FailClosed => SourceClass::Untouchable,
            UnattributedPolicy::Legacy => SourceClass::Logitech,
        };
    };
    if facts.trackpad_like
        || matches!(
            facts.vendor_id,
            Some(APPLE_VENDOR_ID | APPLE_BLUETOOTH_VENDOR_ID)
        )
    {
        return SourceClass::Untouchable;
    }
    if facts.logitech_name || facts.vendor_id == Some(crate::hid::LOGITECH_VENDOR_ID.into()) {
        SourceClass::Logitech
    } else {
        SourceClass::Generic
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(vendor_id: Option<u32>, logitech_name: bool, trackpad_like: bool) -> SourceFacts {
        SourceFacts {
            vendor_id,
            logitech_name,
            trackpad_like,
        }
    }

    /// The decision table: one row per source kind, for both unattributed
    /// policies. Any change to the owner must keep every row.
    #[test]
    fn decision_table() {
        let logitech = Some(u32::from(crate::hid::LOGITECH_VENDOR_ID));
        let cases = [
            (
                Some(facts(logitech, false, false)),
                UnattributedPolicy::FailClosed,
                SourceClass::Logitech,
            ),
            (
                Some(facts(None, true, false)),
                UnattributedPolicy::FailClosed,
                SourceClass::Logitech,
            ),
            (
                Some(facts(Some(0x1234), false, false)),
                UnattributedPolicy::FailClosed,
                SourceClass::Generic,
            ),
            (
                Some(facts(Some(APPLE_VENDOR_ID), false, false)),
                UnattributedPolicy::FailClosed,
                SourceClass::Untouchable,
            ),
            (
                Some(facts(Some(APPLE_BLUETOOTH_VENDOR_ID), false, false)),
                UnattributedPolicy::Legacy,
                SourceClass::Untouchable,
            ),
            (
                Some(facts(Some(0x1234), false, true)),
                UnattributedPolicy::FailClosed,
                SourceClass::Untouchable,
            ),
            (
                None,
                UnattributedPolicy::FailClosed,
                SourceClass::Untouchable,
            ),
            (None, UnattributedPolicy::Legacy, SourceClass::Logitech),
        ];
        for (source, policy, expected) in cases {
            assert_eq!(classify_source(source, policy), expected, "{source:?}");
        }
    }

    #[test]
    fn trackpad_signal_wins_over_a_logitech_name() {
        assert_eq!(
            classify_source(
                Some(facts(None, true, true)),
                UnattributedPolicy::FailClosed
            ),
            SourceClass::Untouchable
        );
    }
}
