use crate::layout;
use crate::rules;
pub use crate::text::{Change, EditKind, NPOS, Text};
use crate::text::{SPACE, lower, tokens};
use std::collections::{BTreeMap, HashSet};

pub type Dictionary = HashSet<Text>;
pub type Replacements = BTreeMap<Text, Text>;
pub type Glossary = BTreeMap<Text, Text>;
pub type CharMap = std::collections::HashMap<u16, u16>;

#[derive(Clone, Debug, Default)]
pub struct GlossaryMatches {
    pub edits: Vec<Change>,
    pub pending: usize,
}

#[derive(Clone, Debug, Default)]
pub struct PhrasePlan {
    pub layout: Vec<Change>,
    pub terms: GlossaryMatches,
    preceding_commas: Vec<Change>,
}

/// Boundaries in the recent input, measured after committed edits.
#[derive(Clone, Copy, Default)]
pub struct InputBoundaries {
    pub literal_end: usize,
    verbatim_end: usize,
}

impl InputBoundaries {
    pub fn truncate(&mut self, len: usize) {
        self.literal_end = self.literal_end.min(len);
        self.verbatim_end = self.verbatim_end.min(len);
    }

    pub fn remove_prefix(&mut self, len: usize) {
        self.literal_end = self.literal_end.saturating_sub(len);
        self.verbatim_end = self.verbatim_end.saturating_sub(len);
    }

    pub fn after_edits(self, edits: &[Change], undo: bool) -> Self {
        let mut next = self;
        let mut original_end = 0;
        let mut updated_end = 0;
        for edit in edits {
            updated_end += edit.start - original_end + edit.to.len();
            original_end = edit.end();
            let shift = |original, updated: &mut usize| {
                if original >= original_end {
                    *updated = *updated - edit.from.len() + edit.to.len();
                } else if original > edit.start {
                    *updated = updated_end;
                }
            };
            shift(self.literal_end, &mut next.literal_end);
            shift(self.verbatim_end, &mut next.verbatim_end);
            if undo || edit.kind != EditKind::Layout {
                next.literal_end = next.literal_end.max(updated_end);
            }
            if undo || edit.kind == EditKind::Glossary {
                next.verbatim_end = next.verbatim_end.max(updated_end);
            }
        }
        next
    }
}

impl PhrasePlan {
    /// Return offsets in the whole recent buffer. Later words can justify a
    /// comma before a spelling correction. Personal replacements stay literal.
    pub fn in_recent_text(mut self, bounds: InputBoundaries) -> Self {
        for edit in self.layout.iter_mut().chain(&mut self.terms.edits) {
            edit.start += bounds.literal_end;
        }
        self.terms.pending = self.terms.pending.saturating_add(bounds.literal_end);
        if !self.preceding_commas.is_empty() {
            self.preceding_commas
                .retain(|edit| edit.start >= bounds.verbatim_end);
            self.preceding_commas.append(&mut self.terms.edits);
            self.terms.edits = std::mem::take(&mut self.preceding_commas);
        }
        self
    }
}

fn ru(c: u16) -> bool {
    (0x430..=0x44f).contains(&c) || c == 0x451
}

fn en(c: u16) -> bool {
    (0x61..=0x7a).contains(&c)
}

fn case_all(text: &[u16], test: fn(u16) -> bool) -> bool {
    !text.is_empty() && text.iter().all(|&c| test(c))
}

pub fn glossary_key(source: &[u16]) -> Text {
    let mut key = Text::new();
    let mut has_letter = false;
    let mut space = false;
    for c in lower(source) {
        if c == SPACE {
            space = !key.is_empty();
            continue;
        }
        let digit = (0x30..=0x39).contains(&c);
        if !ru(c) && !en(c) && !digit && c != u16::from(b'-') {
            return Text::new();
        }
        if c == u16::from(b'-') && (key.is_empty() || space) {
            return Text::new();
        }
        if space {
            key.push(SPACE);
        }
        space = false;
        key.push(c);
        has_letter |= ru(c) || en(c);
    }
    if has_letter && key.len() <= 256 {
        key
    } else {
        Text::new()
    }
}

pub fn valid_glossary_target(target: &[u16]) -> bool {
    if target.is_empty() || target.len() > 256 || target[0] == SPACE || target[target.len() - 1] == SPACE {
        return false;
    }
    String::from_utf16(target).is_ok_and(|text| {
        text.chars()
            .all(|c| !c.is_control() && c != '\u{2028}' && c != '\u{2029}')
    })
}

pub fn glossary_words(entries: &Glossary) -> Dictionary {
    let mut words = Dictionary::new();
    for key in entries.keys() {
        for word in tokens(key, true) {
            if case_all(&word.folded, ru) || case_all(&word.folded, en) {
                words.insert(word.folded.clone());
            }
        }
    }
    words
}

fn exclude_protected(layout: &mut Vec<Change>, terms: &GlossaryMatches) {
    layout.retain(|change| {
        let end = change.end();
        if end > terms.pending {
            return false;
        }
        !terms
            .edits
            .iter()
            .any(|dict| change.start < dict.end() && dict.start < end)
    });
}

pub fn combine_changes(mut layout: Vec<Change>, terms: &GlossaryMatches) -> Vec<Change> {
    exclude_protected(&mut layout, terms);
    layout.extend(terms.edits.iter().cloned());
    layout.sort_by_key(|change| change.start);
    layout
}

/// A decoded word may have been folded into a single spelling or glossary
/// edit. Its resulting alphabet still determines the next input source.
pub fn layout_character(changes: &[Change]) -> Option<u16> {
    changes
        .iter()
        .rev()
        .filter(|edit| edit.kind == EditKind::Layout || !edit.rule_from.is_empty())
        .find_map(|edit| {
            edit.to.iter().copied().find(|&c| {
                let c = crate::text::lower_char(c);
                ru(c) || en(c)
            })
        })
}

pub fn inverse_changes(changes: &[Change]) -> Vec<Change> {
    let mut result = Vec::new();
    let mut old_end = 0;
    let mut new_end = 0;
    for change in changes {
        let start = new_end + (change.start - old_end);
        old_end = change.start + change.from.len();
        new_end = start + change.to.len();
        let mut inverse = change.clone();
        inverse.start = start;
        std::mem::swap(&mut inverse.from, &mut inverse.to);
        result.push(inverse);
    }
    result
}

pub fn append_recent(line: &mut Text, c: u16) {
    const LIMIT: usize = 256;
    if c == 0 || c < SPACE {
        line.clear();
        return;
    }
    line.push(c);
    if line.len() <= LIMIT {
        return;
    }
    let space = line[line.len() - LIMIT - 1..]
        .iter()
        .position(|&x| x == SPACE)
        .map(|at| at + line.len() - LIMIT - 1);
    // A long unbroken identifier must not turn its suffix into a candidate.
    match space {
        None => {
            line.clear();
            line.extend(std::iter::repeat_n(u16::from(b'_'), LIMIT));
        }
        Some(at) => {
            line.drain(..=at);
        }
    }
}

pub fn apply_changes(line: &[u16], changes: &[Change]) -> Text {
    let mut result = line.to_vec();
    for change in changes.iter().rev() {
        let end = change.start + change.from.len();
        if change.start <= result.len() && end <= result.len() {
            result.splice(change.start..end, change.to.iter().copied());
        }
    }
    result
}

pub fn layout_changes(
    line: &[u16],
    map: &CharMap,
    words: &Dictionary,
    tools: &Dictionary,
    typos: &Replacements,
    rule: &dyn Fn(&[u16], &[u16]) -> crate::layout::Rule,
    personal: &Dictionary,
) -> Vec<Change> {
    layout_changes_with_forms(line, map, words, tools, typos, rule, personal, &|_| false, false)
}

// One argument per dictionary: the caller owns each and they differ per app.
#[allow(clippy::too_many_arguments)]
pub fn layout_changes_with_forms(
    line: &[u16],
    map: &CharMap,
    words: &Dictionary,
    tools: &Dictionary,
    typos: &Replacements,
    rule: &dyn Fn(&[u16], &[u16]) -> crate::layout::Rule,
    personal: &Dictionary,
    extra_form: &dyn Fn(&[u16]) -> bool,
    strict: bool,
) -> Vec<Change> {
    layout::changes(
        line,
        |c| map.get(&c).copied(),
        |dictionary, word| match dictionary {
            layout::Dictionary::Words => words.contains(word),
            layout::Dictionary::Tools => tools.contains(word),
            layout::Dictionary::Typos => typos.contains_key(word),
            layout::Dictionary::Personal => personal.contains(word),
            layout::Dictionary::Forms => extra_form(word),
        },
        rule,
        strict,
    )
    .into_iter()
    .map(|edit| edit.own(EditKind::Layout))
    .collect()
}

pub fn match_glossary(line: &[u16], entries: &Glossary, typing: bool) -> GlossaryMatches {
    if entries.is_empty() {
        return GlossaryMatches {
            edits: Vec::new(),
            pending: NPOS,
        };
    }
    let (edits, pending) = rules::glossary(line, typing, |key| {
        let literal = entries.get(key).cloned();
        let mut with_space = key.to_vec();
        with_space.push(SPACE);
        let has_longer = entries
            .range(with_space.clone()..)
            .next()
            .is_some_and(|(candidate, _)| candidate.starts_with(&with_space));
        (literal, has_longer)
    });
    GlossaryMatches {
        edits: edits
            .into_iter()
            .map(|edit| edit.own(EditKind::Glossary))
            .collect(),
        pending: pending.unwrap_or(NPOS),
    }
}

pub fn correction_edits(
    line: &[u16],
    rules: &Replacements,
    tools: &Dictionary,
    guess: Option<&SpellingGuess<'_>>,
) -> Vec<Change> {
    rules::corrections(
        line,
        |word| rules.get(word).cloned(),
        |word| {
            if tools.contains(&lower(word)) {
                return None;
            }
            guess.and_then(|guess| {
                let suggestion = guess(word);
                (!suggestion.is_empty()).then_some(suggestion)
            })
        },
    )
    .into_iter()
    .map(|edit| edit.own(EditKind::Correction))
    .collect()
}

pub fn punctuation_edits(line: &[u16]) -> Vec<Change> {
    rules::punctuation(line)
        .into_iter()
        .map(|edit| edit.own(EditKind::Correction))
        .collect()
}

pub type SpellingGuess<'a> = dyn Fn(&[u16]) -> Text + 'a;

pub type LemmaLookup<'a> = dyn Fn(&[u16]) -> Option<Text> + 'a;

#[derive(Clone, Copy)]
pub enum InputStyle<'a> {
    Literal,
    Spelling(&'a SpellingGuess<'a>),
    Prose {
        preceding: &'a [u16],
        guess: &'a SpellingGuess<'a>,
        lemma: &'a LemmaLookup<'a>,
    },
}

// Map a boundary in edited text to the source. Positions inside a replacement
// map to its start. Callers rewriting a gap also verify the original slice.
fn original_offset(position: usize, marks: &[Change]) -> usize {
    if position == NPOS {
        return NPOS;
    }
    let (mut original, mut spaced) = (0, 0);
    for mark in marks {
        let start = spaced + (mark.start - original);
        if position <= start {
            break;
        }
        let end = start + mark.to.len();
        if position < end {
            return mark.start;
        }
        original = mark.end();
        spaced = end;
    }
    original + (position - spaced)
}

pub fn plan_input(
    line: &[u16],
    mut layout: Vec<Change>,
    glossary: &Glossary,
    spelling: &Replacements,
    style: InputStyle<'_>,
    typing: bool,
) -> PhrasePlan {
    let literal = match_glossary(line, glossary, typing);
    exclude_protected(&mut layout, &literal);
    if !layout.is_empty() {
        let exact = correction_edits(line, spelling, &Dictionary::new(), None);
        exclude_protected(
            &mut layout,
            &GlossaryMatches {
                edits: exact,
                pending: NPOS,
            },
        );
    }
    let decoded = apply_changes(line, &layout);
    let (marks, guess) = match style {
        InputStyle::Literal => (Vec::new(), None),
        InputStyle::Spelling(guess) => (Vec::new(), Some(guess)),
        InputStyle::Prose { preceding, guess, .. } => {
            let context = [preceding, &decoded].concat();
            let mut marks = punctuation_edits(&context);
            marks.retain(|mark| mark.start >= preceding.len());
            for mark in &mut marks {
                mark.start -= preceding.len();
            }
            (marks, Some(guess))
        }
    };
    let spaced;
    let words = if marks.is_empty() {
        &decoded
    } else {
        spaced = apply_changes(&decoded, &marks);
        &spaced
    };
    let literal_pending = literal.pending;
    let mut terms = if marks.is_empty() && layout.is_empty() {
        literal
    } else {
        match_glossary(words, glossary, typing)
    };
    let guess = guess.filter(|_| !crate::spelling::command_line(words));
    terms.edits = combine_changes(
        correction_edits(words, spelling, &Dictionary::new(), guess),
        &terms,
    );
    let mut preceding_commas = Vec::new();
    if let InputStyle::Prose { preceding, lemma, .. } = style {
        // Check the corrected words, including recent context preceding a glossary
        // replacement. Only edit a gap that also exists in the original input.
        let corrected = apply_changes(words, &terms.edits);
        let context = [preceding, &corrected].concat();
        let mut commas = Vec::new();
        for mark in rules::clause_commas(&context, lemma) {
            if mark.start < preceding.len() {
                if mark.range().end <= preceding.len() {
                    preceding_commas.push(mark.own(EditKind::Correction));
                }
                continue;
            }
            let start = original_offset(mark.start - preceding.len(), &terms.edits);
            let end = original_offset(mark.range().end - preceding.len(), &terms.edits);
            if words.get(start..end) == Some(mark.from) {
                commas.push(Change::new(
                    start,
                    mark.from.to_vec(),
                    mark.to,
                    EditKind::Correction,
                ));
            }
        }
        terms.edits = combine_changes(commas, &terms);
    }
    terms.pending = original_offset(terms.pending, &marks).min(literal_pending);
    if !marks.is_empty() {
        for edit in &mut terms.edits {
            let start = original_offset(edit.start, &marks);
            let end = original_offset(edit.end(), &marks);
            edit.start = start;
            edit.from = decoded[start..end].to_vec();
        }
        terms.edits = combine_changes(marks, &terms);
    }
    keep_original_ranges(line, &layout, &mut terms.edits);
    PhrasePlan {
        layout,
        terms,
        preceding_commas,
    }
}

pub use crate::spelling::spelling_suggestion;

fn keep_original_ranges(line: &[u16], layout: &[Change], edits: &mut [Change]) {
    for entry in edits {
        let length = entry.from.len();
        let last = layout
            .iter()
            .rev()
            .find(|change| change.start >= entry.start && change.start < entry.start + length);
        let Some(last) = last else { continue };
        entry.from = line[entry.start..entry.start + length].to_vec();
        entry.rule_from = last.from.clone();
        entry.rule_to = last.to.clone();
    }
}
