use crate::text::{Text, all, english, lower, russian};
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
            .map(|key| if alternate { key.alternate } else { key.original })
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
