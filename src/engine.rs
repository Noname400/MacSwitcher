use crate::text::{Text, all, english, lower, lower_char, russian};
use crate::vocabulary::contains_russian;
use std::collections::HashSet;

pub type Dictionary = HashSet<Text>;

pub use crate::layout::Rule;

#[derive(Clone, Copy, Default)]
pub struct Key {
    pub code: u16,
    pub flags: u64,
    pub original: u16,
    pub alternate: u16,
}

// Holds at most one word and one trailing space at the current insertion point.
#[derive(Default)]
pub struct Word {
    keys: Vec<Key>,
    space: bool,
    blocked: bool,
    flipped: bool,
}

pub fn should_convert(
    source: &[u16],
    alternate: &[u16],
    rule: Rule,
    original_known: bool,
    alternate_known: bool,
) -> bool {
    match rule {
        Rule::Convert => true,
        Rule::Keep => false,
        Rule::Unknown => {
            alternate.len() >= 2
                && !original_known
                && alternate_known
                && !contains_russian(source)
                && alternate[1..].iter().all(|&c| lower_char(c) == c)
        }
    }
}

impl Word {
    pub fn clear(&mut self) {
        self.keys.clear();
        self.space = false;
        self.blocked = false;
        self.flipped = false;
    }

    pub fn invalidate(&mut self) {
        self.clear();
        self.blocked = true;
    }

    pub fn append(&mut self, key: Key) {
        if self.space {
            self.clear();
        }
        // Continuing an explicitly flipped word changes the undo boundary.
        if self.blocked {
            return;
        }
        if self.flipped || key.original == 0 || key.alternate == 0 || self.keys.len() >= 64 {
            self.invalidate();
            return;
        }
        self.keys.push(key);
    }

    pub fn backspace(&mut self) {
        if self.blocked {
            return;
        }
        if self.space {
            self.space = false;
        } else if self.flipped || self.keys.is_empty() {
            self.invalidate();
        } else {
            self.keys.pop();
        }
    }

    pub fn space(&mut self) {
        if self.blocked || self.space || self.keys.is_empty() {
            self.clear();
        } else {
            self.space = true;
        }
    }

    pub fn flip(&mut self) {
        self.flipped = !self.flipped;
    }

    pub fn text(&self, alternate: bool) -> Text {
        self.keys
            .iter()
            .map(|key| {
                if alternate {
                    key.alternate
                } else {
                    key.original
                }
            })
            .collect()
    }

    pub fn can_flip(&self) -> bool {
        if self.keys.is_empty() || self.blocked {
            return false;
        }
        if self.flipped {
            return true;
        }
        let target = lower(&self.text(true));
        all(&target, english) || all(&target, russian)
    }

    pub fn should_correct(&self, rule: Rule, words: &Dictionary) -> bool {
        if self.space || self.flipped || !self.can_flip() || rule == Rule::Keep {
            return false;
        }
        let source = lower(&self.text(false));
        let alternate = self.text(true);
        should_convert(
            &source,
            &alternate,
            rule,
            words.contains(&source),
            words.contains(&lower(&alternate)),
        )
    }

    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    pub fn trailing_space(&self) -> bool {
        self.space
    }

    pub fn flipped(&self) -> bool {
        self.flipped
    }

    pub fn starts_new_word(&self) -> bool {
        self.space || (self.keys.is_empty() && !self.blocked)
    }
}
