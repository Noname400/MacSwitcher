use crate::text::{Change, EditKind, NPOS, Text, lower_char, russian};

pub fn can_retype_glossary_word(line: &[u16], typed: &[u16], edits: &[Change]) -> bool {
    let [edit] = edits else {
        return false;
    };
    edit.kind == EditKind::Glossary
        && !typed.is_empty()
        && edit.from == typed
        && edit.end() == line.len()
        && line.get(edit.start..).is_some_and(|suffix| suffix == typed)
        && (edit.start == 0 || line[edit.start - 1] == b' ' as u16)
        && typed.iter().all(|&unit| russian(lower_char(unit)))
        && !edit.to.is_empty()
        && edit.to.iter().all(|&unit| u8::try_from(unit).is_ok_and(|byte| byte.is_ascii_alphabetic()))
}

// Some terminals expose the visible screen but no insertion point. In that case,
// accept only one possible source on screen. A caret, when available, anchors it.
pub struct TerminalEdit {
    before: Text,
    after: Text,
    visible: Text,
    prefix: Text,
    tail: Text,
    start: usize,
}

impl TerminalEdit {
    pub fn new(before: Text, after: Text) -> Self {
        let last = before.iter().rposition(|&c| c != u16::from(b' '));
        let visible = match last {
            Some(at) => before[..=at].to_vec(),
            None => Text::new(),
        };
        Self {
            before,
            after,
            visible,
            prefix: Text::new(),
            tail: Text::new(),
            start: NPOS,
        }
    }

    pub fn locate(&mut self, screen: &[u16], caret: usize) -> bool {
        if self.visible.is_empty() || self.after.is_empty() {
            return false;
        }
        if caret != NPOS {
            if let Some(pos) = caret.checked_sub(self.before.len())
                && matches_at(screen, pos, &self.visible) && self.remember(screen, pos) {
                    return true;
                }
            // Some terminal accessibility views omit the final typed space and
            // report the caret at the end of the last rendered word.
            if self.before.len() != self.visible.len()
                && screen.get(caret..).is_some_and(|tail| {
                    tail.is_empty() || matches!(tail[0], 10 | 13)
                })
                && let Some(pos) = caret.checked_sub(self.visible.len()) {
                    return matches_at(screen, pos, &self.visible) && self.remember(screen, pos);
                }
            return false;
        }
        let pos = find(screen, &self.visible);
        if pos == NPOS || find(&screen[pos + 1..], &self.visible) != NPOS {
            return false;
        }
        self.remember(screen, pos)
    }

    pub fn original_visible(&self, screen: &[u16]) -> bool {
        self.source_at(screen, &[])
    }

    pub fn paste_visible(&self, screen: &[u16]) -> bool {
        self.source_at(screen, &self.after)
    }

    pub fn probe_visible(&self, screen: &[u16], probe: u16) -> bool {
        let mut wanted = self.after.clone();
        wanted.extend_from_slice(&self.before);
        wanted.push(probe);
        self.matches(screen, &wanted)
    }

    pub fn replacement_visible(&self, screen: &[u16], caret: usize) -> bool {
        self.line_visible(screen, caret, &self.after)
    }

    pub fn original_restored(&self, screen: &[u16], caret: usize) -> bool {
        self.line_visible(screen, caret, &self.before)
    }

    fn line_visible(&self, screen: &[u16], caret: usize, input: &[u16]) -> bool {
        let Some(row) = screen.get(self.start..) else {
            return false;
        };
        let row = &row[..row_end(row)];
        let mut wanted = input.to_vec();
        wanted.extend_from_slice(&self.tail);
        let wanted = without_trailing_spaces(&wanted);
        let caret_matches = caret == NPOS
            || caret == self.start + input.len()
            || (self.tail.is_empty()
                && caret == self.start + row.len()
                && row.len() < input.len());
        caret_matches && without_trailing_spaces(row) == wanted && self.matches(screen, wanted)
    }

    pub fn locate_agent_prompt(&mut self, screen: &[u16], leading: &[u16], caret: usize) -> bool {
        if self.visible.is_empty() || self.after.is_empty() {
            return false;
        }
        let mut input = NPOS;
        let mut row_end = 0;
        // Anchor to the newest visible prompt first. A word like "деплой"
        // can also appear earlier in the visible transcript.
        let mut row = 0;
        while row < screen.len() {
            let end = screen[row..]
                .iter()
                .position(|&c| c == u16::from(b'\r') || c == u16::from(b'\n'))
                .map_or(screen.len(), |at| row + at);
            let marker = skip_padding(screen, row, end);
            if marker < end
                && screen[marker] == '›' as u16
                && (marker + 1 == end || TerminalEdit::is_padding(screen[marker + 1]))
            {
                input = skip_padding(screen, marker + 1, end);
                row_end = end;
            }
            row = end + 1;
        }
        if input == NPOS {
            return false;
        }
        if leading.len() > row_end - input || !matches_at(screen, input, leading) {
            return false;
        }
        let pos = input + leading.len();
        if self.visible.len() > row_end - pos || !matches_at(screen, pos, &self.visible) {
            return false;
        }
        let visible_end = pos + self.visible.len();
        if skip_padding(screen, visible_end, row_end) != row_end {
            return false;
        }
        // Some AX snapshots clip the caret to the last rendered character
        // when they also trim the space that triggered correction.
        if caret != NPOS
            && caret != pos + self.before.len()
            && !(caret == visible_end && visible_end == row_end && self.visible.len() < self.before.len())
        {
            return false;
        }
        self.remember(screen, pos)
    }

    pub fn start(&self) -> usize {
        self.start
    }

    fn is_padding(c: u16) -> bool {
        c == u16::from(b' ') || c == 0x00a0
    }

    fn remember(&mut self, screen: &[u16], pos: usize) -> bool {
        // A pre-existing copy cannot serve as evidence that our paste happened.
        let mut pasted = self.after.clone();
        pasted.extend_from_slice(&self.visible);
        if matches_at(screen, pos, &pasted) {
            return false;
        }
        self.start = pos;
        let left = pos.min(32);
        self.prefix = screen[pos - left..pos].to_vec();
        let row = &screen[pos..];
        let end = row_end(row);
        self.tail = row[self.before.len().min(end)..end].to_vec();
        self.original_visible(screen)
    }

    fn source_at(&self, screen: &[u16], prefix: &[u16]) -> bool {
        let mut with_source = prefix.to_vec();
        with_source.extend_from_slice(&self.before);
        if self.matches(screen, &with_source) {
            return true;
        }
        // A terminal may trim blank cells at the end of a rendered row.
        let mut with_visible = prefix.to_vec();
        with_visible.extend_from_slice(&self.visible);
        if !self.matches(screen, &with_visible) {
            return false;
        }
        let mut end = self.start + prefix.len() + self.visible.len();
        while end < screen.len() && Self::is_padding(screen[end]) {
            end += 1;
        }
        end == screen.len()
            || screen[end] == u16::from(b'\n')
            || screen[end] == u16::from(b'\r')
    }

    fn matches(&self, screen: &[u16], wanted: &[u16]) -> bool {
        self.start != NPOS
            && self.start <= screen.len()
            && self.start >= self.prefix.len()
            && matches_at(screen, self.start - self.prefix.len(), &self.prefix)
            && matches_at(screen, self.start, wanted)
    }
}

fn row_end(row: &[u16]) -> usize {
    row.iter()
        .position(|&c| c == b'\n' as u16 || c == b'\r' as u16)
        .unwrap_or(row.len())
}

fn without_trailing_spaces(text: &[u16]) -> &[u16] {
    let end = text.iter().rposition(|&c| !TerminalEdit::is_padding(c)).map_or(0, |at| at + 1);
    &text[..end]
}

fn matches_at(screen: &[u16], pos: usize, wanted: &[u16]) -> bool {
    screen.get(pos..).is_some_and(|suffix| {
        suffix.len() >= wanted.len()
            && suffix.iter().zip(wanted).all(|(&actual, &expected)| {
                actual == expected || (TerminalEdit::is_padding(actual) && TerminalEdit::is_padding(expected))
            })
    })
}

fn find(haystack: &[u16], needle: &[u16]) -> usize {
    if needle.is_empty() || needle.len() > haystack.len() {
        return NPOS;
    }
    let mut offset = 0;
    while offset + needle.len() <= haystack.len() {
        if &haystack[offset..offset + needle.len()] == needle {
            return offset;
        }
        offset += 1;
    }
    NPOS
}

// Skip spaces and non-breaking spaces inside a rendered row.
fn skip_padding(screen: &[u16], mut offset: usize, end: usize) -> usize {
    while offset < end && TerminalEdit::is_padding(screen[offset]) {
        offset += 1;
    }
    offset
}
