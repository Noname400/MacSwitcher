// Shared UTF-16 text helpers. Layout, rules and phrase planning operate on
// UTF-16 units so one unit always corresponds to one physical key.

pub type Text = Vec<u16>;
pub const SPACE: u16 = b' ' as u16;
pub const CLAUSE_MARKS: &str = ",;:.!?…";
pub const NPOS: usize = usize::MAX;

pub fn lower_char(c: u16) -> u16 {
    match c {
        0x41..=0x5a | 0x410..=0x42f => c + 32,
        0x401 => 0x451,
        _ => c,
    }
}

pub fn upper_char(c: u16) -> u16 {
    match c {
        0x61..=0x7a | 0x430..=0x44f => c - 32,
        0x451 => 0x401,
        _ => c,
    }
}

pub fn lower(text: &[u16]) -> Text {
    text.iter().copied().map(lower_char).collect()
}

pub fn russian(c: u16) -> bool {
    matches!(c, 0x430..=0x44f | 0x451)
}

pub fn english(c: u16) -> bool {
    matches!(c, 0x61..=0x7a)
}

pub fn all(text: &[u16], predicate: fn(u16) -> bool) -> bool {
    !text.is_empty() && text.iter().copied().all(predicate)
}

pub fn in_chars(c: u16, chars: &str) -> bool {
    chars.encode_utf16().any(|value| value == c)
}

pub fn equals(text: &[u16], expected: &str) -> bool {
    text.iter().copied().eq(expected.encode_utf16())
}

pub fn joined(left: &[u16], right: &[u16]) -> Text {
    left.iter()
        .copied()
        .chain(std::iter::once(SPACE))
        .chain(right.iter().copied())
        .collect()
}

pub struct Token<'a> {
    pub start: usize,
    pub raw: &'a [u16],
    pub folded: Text,
}

impl Token<'_> {
    pub fn end(&self) -> usize {
        self.start + self.raw.len()
    }

    pub fn has_internal_capitals(&self) -> bool {
        self.raw.get(1..) != self.folded.get(1..)
    }
}

pub(crate) fn space_between(line: &[u16], left: &Token<'_>, right: &Token<'_>) -> bool {
    let gap = &line[left.end()..right.start];
    !gap.is_empty() && gap.iter().all(|&c| c == SPACE)
}

// Only natural-language tokens participate. Keep inline code, flags, paths,
// identifiers and quoted shell fragments out of spelling and layout rules.
pub fn tokens(line: &[u16], glossary: bool) -> Vec<Token<'_>> {
    let mut list = Vec::new();
    let mut inside_code = false;
    let mut offset = 0;
    while offset < line.len() {
        if line[offset] <= SPACE {
            offset += 1;
            continue;
        }
        let mut start = offset;
        let mut code = inside_code;
        let mut leading = true;
        while offset < line.len() && line[offset] > SPACE {
            let c = line[offset];
            if c == u16::from(b'`') {
                // The backtick key is ё on the Russian layout (`dc``, `x`v`).
                // It opens code only at the start of a word and only when
                // the line closes it later.
                if inside_code {
                    inside_code = false;
                    code = true;
                } else if leading && line[offset + 1..].contains(&c) {
                    inside_code = true;
                    code = true;
                }
            }
            leading = leading && in_chars(c, "«“(\\\"");
            offset += 1;
        }
        let mut end = offset;
        while start < end && in_chars(line[start], "«“(\\\"") {
            start += 1;
        }
        while end > start && (in_chars(line[end - 1], "»”)\\\"") || in_chars(line[end - 1], CLAUSE_MARKS))
        {
            end -= 1;
        }
        let word = &line[start..end];
        let protected = code
            || word.iter().any(|&c| in_chars(c, "/\\_=@#$|:"))
            || word.first() == Some(&u16::from(b'-'))
            || (!glossary && word.contains(&u16::from(b'-')));
        let raw = if protected { &line[start..start] } else { word };
        list.push(Token {
            start,
            raw,
            folded: lower(raw),
        });
    }
    list
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKind {
    Layout,
    Correction,
    Glossary,
}

#[derive(Clone, Debug)]
pub struct Change {
    pub start: usize,
    pub from: Text,
    pub to: Text,
    pub rule_from: Text,
    pub rule_to: Text,
    pub kind: EditKind,
}

impl Change {
    pub fn new(start: usize, from: Text, to: Text, kind: EditKind) -> Self {
        Self {
            start,
            from,
            to,
            rule_from: Text::new(),
            rule_to: Text::new(),
            kind,
        }
    }

    pub fn end(&self) -> usize {
        self.start + self.from.len()
    }
}

// All buffers are borrowed for a single call. Editing code copies the text
// synchronously before the source line is released.
pub struct Edit<'a> {
    pub start: usize,
    pub from: &'a [u16],
    pub to: Text,
    pub rule_source: Text,
    pub rule_target: Text,
}

impl<'a> Edit<'a> {
    pub fn literal(start: usize, from: &'a [u16], to: Text) -> Self {
        Self {
            start,
            from,
            to,
            rule_source: Text::new(),
            rule_target: Text::new(),
        }
    }

    pub fn range(&self) -> std::ops::Range<usize> {
        self.start..self.start + self.from.len()
    }

    pub fn own(self, kind: EditKind) -> Change {
        Change {
            start: self.start,
            from: self.from.to_vec(),
            to: self.to,
            rule_from: self.rule_source,
            rule_to: self.rule_target,
            kind,
        }
    }
}
