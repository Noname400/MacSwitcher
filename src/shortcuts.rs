// Store physical key codes so shortcuts work in either input language.

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub code: u16,
    pub modifiers: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyUse {
    Text,
    Shortcut,
    Prefix,
    PrefixCommand,
    Correction,
}

pub fn key_use(
    key: Chord,
    correction: Chord,
    terminal_context: bool,
    prefix_pending: bool,
    matches_prefix: bool,
    has_command_modifiers: bool,
) -> KeyUse {
    if prefix_pending {
        return KeyUse::PrefixCommand;
    }
    if terminal_context && matches_prefix {
        return KeyUse::Prefix;
    }
    if key == correction {
        return KeyUse::Correction;
    }
    if has_command_modifiers {
        KeyUse::Shortcut
    } else {
        KeyUse::Text
    }
}
