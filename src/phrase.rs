use crate::layout;
use crate::rules;
pub use crate::text::{Change, EditKind, NPOS, Text};
use crate::text::{SPACE, Token, in_chars, lower, tokens};
use std::collections::{BTreeMap, HashSet};

pub type Dictionary = HashSet<Text>;
pub type Replacements = BTreeMap<Text, Text>;
pub type Glossary = BTreeMap<Text, Text>;
pub type TopicMarkers = BTreeMap<Text, String>;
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

fn in_text(c: u16, chars: &[u16]) -> bool {
    chars.contains(&c)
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
    if target.is_empty()
        || target.len() > 256
        || target[0] == SPACE
        || target[target.len() - 1] == SPACE
    {
        return false;
    }
    String::from_utf16(target).is_ok_and(|text| {
        text.chars().all(|c| !c.is_control() && c != '\u{2028}' && c != '\u{2029}')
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

pub fn proof_with_glossary(
    line: &[u16],
    terms: &GlossaryMatches,
    proof_plain: impl Fn(&[u16]) -> Text,
) -> Text {
    let mut cursor = 0;
    let mut result = Text::new();
    for edit in &terms.edits {
        if edit.start > cursor {
            result.extend_from_slice(&proof_plain(&line[cursor..edit.start]));
        }
        result.extend_from_slice(&edit.to);
        cursor = edit.start + edit.from.len();
    }
    if cursor < line.len() {
        result.extend_from_slice(&proof_plain(&line[cursor..]));
    }
    result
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

pub fn detect_topic(line: &[u16], custom: &TopicMarkers) -> String {
    let markers: &[(&str, &str)] = &[
        ("git", "Git"),
        ("github", "Git"),
        ("gitlab", "Git"),
        ("commit", "Git"),
        ("коммит", "Git"),
        ("rebase", "Git"),
        ("tmux", "Terminal"),
        ("zsh", "Terminal"),
        ("bash", "Terminal"),
        ("терминал", "Terminal"),
        ("docker", "Docker"),
        ("dockerfile", "Docker"),
        ("compose", "Docker"),
        ("докер", "Docker"),
        ("deepseek", "ИИ"),
        ("ollama", "ИИ"),
        ("llm", "ИИ"),
        ("ии", "ИИ"),
    ];
    let mut scores: BTreeMap<String, u32> = BTreeMap::new();
    for word in tokens(line, true) {
        if let Some(own) = custom.get(&word.folded) {
            *scores.entry(own.clone()).or_default() += 1;
            continue;
        }
        if let Some((_, topic)) = markers
            .iter()
            .find(|(marker, _)| crate::text::equals(&word.folded, marker))
        {
            *scores.entry((*topic).to_string()).or_default() += 1;
        }
    }
    let mut high = 0;
    let mut best = String::new();
    for (topic, n) in scores {
        if n > high {
            high = n;
            best = topic;
        } else if n == high {
            best.clear();
        }
    }
    best
}

fn prose_letter(c: u16) -> bool {
    ru(c) || en(c)
}

fn punctuate(line: &[u16]) -> Text {
    let edits = punctuation_edits(line);
    apply_changes(line, &edits)
}

pub fn rule_prefixes(rules: &Replacements) -> Dictionary {
    let mut prefixes = Dictionary::new();
    for key in rules.keys() {
        let mut pos = key.iter().position(|&c| c == SPACE);
        while let Some(at) = pos {
            prefixes.insert(key[..at].to_vec());
            pos = key[at + 1..]
                .iter()
                .position(|&c| c == SPACE)
                .map(|next| at + 1 + next);
        }
    }
    prefixes
}

pub fn pending_rule_start(line: &[u16], prefixes: &Dictionary) -> usize {
    if prefixes.is_empty() || line.is_empty() || line[line.len() - 1] == SPACE {
        return NPOS;
    }
    let list = tokens(line, false);
    let from = if list.len() > 2 { list.len() - 2 } else { 0 };
    for token in &list[from..] {
        if !token.raw.is_empty() && prefixes.contains(&lower(&line[token.start..])) {
            return token.start;
        }
    }
    NPOS
}

pub fn valid_topic_marker(source: &[u16]) -> bool {
    let s = lower(source);
    if s.is_empty() || !prose_letter(s[0]) || s[s.len() - 1] == u16::from(b'-') {
        return false;
    }
    s.iter()
        .all(|&c| prose_letter(c) || (0x30..=0x39).contains(&c) || c == u16::from(b'-'))
}

pub fn valid_rule_source(s: &[u16]) -> bool {
    let list = tokens(s, false);
    if s.is_empty()
        || list.is_empty()
        || list.len() > 3
        || list[0].start != 0
        || list[list.len() - 1].start + list[list.len() - 1].raw.len() != s.len()
    {
        return false;
    }
    list.iter()
        .all(|token| case_all(&token.folded, ru) || case_all(&token.folded, en))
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
    layout_changes_with_forms(line, map, words, tools, typos, rule, personal, &|_| false)
}

pub fn layout_changes_with_forms(
    line: &[u16],
    map: &CharMap,
    words: &Dictionary,
    tools: &Dictionary,
    typos: &Replacements,
    rule: &dyn Fn(&[u16], &[u16]) -> crate::layout::Rule,
    personal: &Dictionary,
    extra_form: &dyn Fn(&[u16]) -> bool,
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
    guess: Option<&dyn Fn(&[u16]) -> Text>,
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

pub fn known_corrections(line: &[u16], rules: &Replacements) -> Vec<Change> {
    let marks = punctuation_edits(line);
    let words = correction_edits(line, rules, &Dictionary::new(), None);
    if marks.is_empty() {
        words
    } else {
        combine_changes(
            marks,
            &GlossaryMatches {
                edits: words,
                pending: NPOS,
            },
        )
    }
}

pub fn agent_prompt_allows(line: &[u16], start: usize, edits: &[Change]) -> bool {
    let mut first = NPOS;
    for edit in edits {
        if edit.kind == EditKind::Glossary {
            return true;
        }
        if edit.kind == EditKind::Layout {
            first = first.min(edit.start);
        }
    }
    if first > line.len() || first < start {
        return false;
    }
    // A normal shell command may use the same prompt glyph. In agent mode
    // only start after whitespace or preceding Russian prose.
    let leading = lower(&line[start..first]);
    leading
        .iter()
        .all(|&c| ru(c) || in_text(c, &" .,!?—".encode_utf16().collect::<Vec<_>>()))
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
        InputStyle::Prose {
            preceding, guess, ..
        } => {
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
    terms.edits = combine_changes(
        correction_edits(words, spelling, &Dictionary::new(), guess),
        &terms,
    );
    let mut preceding_commas = Vec::new();
    if let InputStyle::Prose {
        preceding, lemma, ..
    } = style
    {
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

/// Restrict native lookups on hypothetical spellings to plausible inflections
/// of a bundled English word. The macOS lemmatizer confirms the actual form.
fn plausible_inflection(word: &[u16], words: &Dictionary) -> bool {
    for suffix in ["s", "es", "ies", "ed", "ing", "er", "est"] {
        if word.len() <= suffix.len() + 2
            || !word[word.len() - suffix.len()..]
                .iter()
                .copied()
                .eq(suffix.encode_utf16())
        {
            continue;
        }
        let stem = &word[..word.len() - suffix.len()];
        if words.contains(stem) {
            return true;
        }
        if suffix == "ies" || stem.ends_with(&[b'i' as u16]) {
            let mut base = if suffix == "ies" {
                stem
            } else {
                &stem[..stem.len() - 1]
            }
            .to_vec();
            base.push(b'y' as u16);
            if words.contains(&base) {
                return true;
            }
        }
        let mut base = stem.to_vec();
        base.push(b'e' as u16);
        if words.contains(&base)
            || (stem[stem.len() - 1] == stem[stem.len() - 2]
                && words.contains(&stem[..stem.len() - 1]))
        {
            return true;
        }
    }
    false
}

pub fn spelling_suggestion(
    word: &[u16],
    words: &Dictionary,
    lemma: &dyn Fn(&[u16]) -> Option<Text>,
) -> Text {
    let mut candidate = lower(word);
    let latin = case_all(&candidate, en);
    let known = |text: &[u16]| words.contains(text) || crate::vocabulary::contains_russian(text);
    if !(5..=24).contains(&candidate.len())
        || (!latin && !case_all(&candidate, ru))
        || known(&candidate)
    {
        return Text::new();
    }

    let mut found = None;
    let mut consider = |form: &[u16]| {
        if known(form)
            || (latin
                && plausible_inflection(form, words)
                && lemma(form).is_some_and(|base| base != form && words.contains(&base)))
        {
            if found.as_deref().is_some_and(|previous| previous != form) {
                return false;
            }
            found = Some(form.to_vec());
        }
        true
    };
    for i in 1..candidate.len() {
        if candidate[i - 1] == candidate[i] {
            // Removing any one letter from the same run gives the same word.
            if i == 1 || candidate[i - 2] != candidate[i] {
                let mut shorter = candidate.clone();
                shorter.remove(i);
                if !consider(&shorter) {
                    return Text::new();
                }
            }
        } else {
            candidate.swap(i - 1, i);
            if !consider(&candidate) {
                return Text::new();
            }
            candidate.swap(i - 1, i);
        }
    }
    // A real inflected word or proper name can be absent from the bundled lists.
    match found {
        Some(replacement) if lemma(&candidate).is_none() => replacement,
        _ => Text::new(),
    }
}

pub fn plan_phrase(
    line: &[u16],
    mut layout: Vec<Change>,
    glossary: &Glossary,
    rules: &Replacements,
    pending_rule: usize,
    typing: bool,
) -> PhrasePlan {
    let mut terms = match_glossary(line, glossary, typing);
    // Protect literal rules before decoding. Punctuation must wait because
    // characters like the comma key can be letters in the other layout.
    if !terms
        .edits
        .iter()
        .any(|change| change.end() > pending_rule)
    {
        terms.pending = terms.pending.min(pending_rule);
    }
    let corrections = combine_changes(correction_edits(line, rules, &Dictionary::new(), None), &terms);
    terms.edits = corrections;
    exclude_protected(&mut layout, &terms);
    if layout.is_empty() {
        let combined = combine_changes(punctuation_edits(line), &terms);
        terms.edits = combined;
        return PhrasePlan {
            layout,
            terms,
            ..Default::default()
        };
    }

    // Layout maps one UTF-16 unit per key, so edits still use original offsets.
    let decoded_line = apply_changes(line, &layout);
    let mut decoded = match_glossary(&decoded_line, glossary, typing);
    decoded.pending = decoded.pending.min(terms.pending);
    let combined = combine_changes(known_corrections(&decoded_line, rules), &decoded);
    decoded.edits = combined;
    keep_original_ranges(line, &layout, &mut decoded.edits);
    PhrasePlan {
        layout,
        terms: decoded,
        ..Default::default()
    }
}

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

pub fn proofread(
    line: &[u16],
    rules: &Replacements,
    guess: &dyn Fn(&[u16]) -> Text,
    tools: &Dictionary,
) -> Text {
    let spaced = punctuate(line);
    let corrections = correction_edits(&spaced, rules, tools, Some(guess));
    punctuate(&apply_changes(&spaced, &corrections))
}

pub fn check_grammar_runs(
    line: &[u16],
    tools: &Dictionary,
    check: &dyn Fn(&[u16], bool) -> Text,
) -> Text {
    let list = tokens(line, false);
    let mut edits: Vec<Change> = Vec::new();
    let (mut start, mut end, mut count) = (0, 0, 0);
    let mut is_english = false;
    let flush = |edits: &mut Vec<Change>, start: usize, end: usize, count: usize, english: bool| {
        if count >= 2 {
            let old = line[start..end].to_vec();
            let corrected = check(&old, english);
            if !corrected.is_empty() && corrected != old {
                let mut change = Change::new(start, old, corrected, EditKind::Correction);
                change.rule_from = Text::new();
                change.rule_to = Text::new();
                edits.push(change);
            }
        }
    };
    for token in &list {
        let latin = case_all(&token.folded, en);
        let contiguous = token.raw.get(1..) == token.folded.get(1..);
        if (!latin && !case_all(&token.folded, ru))
            || !contiguous
            || tools.contains(&token.folded)
        {
            flush(&mut edits, start, end, count, is_english);
            count = 0;
            continue;
        }
        let separator_ok = count == 0
            || (latin == is_english
                && !line[end..token.start]
                    .iter()
                    .any(|&c| !in_chars(c, " ,.!?:;—-")));
        if !separator_ok {
            flush(&mut edits, start, end, count, is_english);
            count = 0;
        }
        if count == 0 {
            start = token.start;
            is_english = latin;
        }
        end = token.start + token.raw.len();
        count += 1;
    }
    flush(&mut edits, start, end, count, is_english);
    apply_changes(line, &edits)
}

fn similar_spelling(a: &[u16], b: &[u16]) -> bool {
    if a.len() > 64 || b.len() > 64 || a.len() < 3 || b.len() < 2 {
        return false;
    }
    let limit = if a.len() >= 7 { 2 } else { 1 };
    if a.len() > b.len() + limit || b.len() > a.len() + limit {
        return false;
    }
    let m = b.len();
    let mut previous: Vec<usize> = (0..=m).collect();
    let mut row = vec![0usize; m + 1];
    let mut older = vec![0usize; m + 1];
    for i in 1..=a.len() {
        row[0] = i;
        for j in 1..=m {
            row[j] = (previous[j] + 1)
                .min(row[j - 1] + 1)
                .min(previous[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(older[j - 2] + 1);
            }
        }
        std::mem::swap(&mut older, &mut previous);
        std::mem::swap(&mut previous, &mut row);
    }
    previous[m] <= limit
}

fn save_gap(
    a: &[Token<'_>],
    b: &[Token<'_>],
    source: &[u16],
    result: &[u16],
    learned: &mut Replacements,
    i: usize,
    j: usize,
    from: usize,
    to: usize,
) {
    if i - from != j - to {
        return;
    }
    for n in 0..(i - from) {
        let old = &a[from + n];
        let chosen = &b[to + n];
        if ((case_all(&old.folded, ru) && case_all(&chosen.folded, ru))
            || (case_all(&old.folded, en) && case_all(&chosen.folded, en)))
            && old.folded != chosen.folded
            && similar_spelling(&old.folded, &chosen.folded)
        {
            learned.insert(old.folded.clone(), chosen.raw.to_vec());
        }
    }
    let _ = (source, result);
}

pub fn learn_corrections(source: &[u16], result: &[u16]) -> Replacements {
    // Match unchanged words to isolate approved edits, even if another sentence was rewritten.
    let a = tokens(source, false);
    let b = tokens(result, false);
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if !a[i].raw.is_empty() && a[i].folded == b[j].folded {
                1 + lcs[i + 1][j + 1]
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let mut learned = Replacements::new();
    let (mut i, mut j, mut from, mut to) = (0, 0, 0, 0);
    while i < n && j < m {
        if !a[i].raw.is_empty() && a[i].folded == b[j].folded {
            save_gap(&a, &b, source, result, &mut learned, i, j, from, to);
            if (case_all(&a[i].folded, en) || case_all(&a[i].folded, ru))
                && a[i].raw != b[j].raw
            {
                learned.insert(a[i].folded.clone(), b[j].raw.to_vec());
            }
            // Learn a local punctuation choice when the same neighboring words were approved.
            if i > 0
                && j > 0
                && i == from
                && j == to
                && case_all(&a[i - 1].folded, prose_letter)
                && case_all(&a[i].folded, prose_letter)
            {
                let old_end = a[i - 1].start + a[i - 1].raw.len();
                let new_end = b[j - 1].start + b[j - 1].raw.len();
                let old_gap = &source[old_end..a[i].start];
                let new_gap = &result[new_end..b[j].start];
                let plain = !old_gap.iter().any(|&c| !in_chars(c, " ,;:—-"));
                let allowed = new_gap == u16vec(" ")
                    || new_gap == u16vec(", ")
                    || new_gap == u16vec(" — ")
                    || new_gap == u16vec("; ")
                    || new_gap == u16vec(": ");
                if old_gap != new_gap && plain && allowed {
                    let mut key = a[i - 1].folded.clone();
                    key.extend_from_slice(old_gap);
                    key.extend_from_slice(&a[i].folded);
                    let mut value = b[j - 1].raw.to_vec();
                    value.extend_from_slice(new_gap);
                    value.extend_from_slice(b[j].raw);
                    learned.insert(key, value);
                }
            }
            i += 1;
            j += 1;
            from = i;
            to = j;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    save_gap(&a, &b, source, result, &mut learned, n, m, from, to);
    learned
}

fn u16vec(value: &str) -> Text {
    value.encode_utf16().collect()
}

pub fn preserves_numbers(before: &[u16], after: &[u16]) -> bool {
    fn numbers(s: &[u16]) -> Vec<Text> {
        let mut values = Vec::new();
        let mut i = 0;
        while i < s.len() {
            if !(0x30..=0x39).contains(&s[i]) {
                i += 1;
                continue;
            }
            let start = i;
            i += 1;
            while i < s.len() && (0x30..=0x39).contains(&s[i]) {
                i += 1;
            }
            values.push(s[start..i].to_vec());
        }
        values
    }
    numbers(before) == numbers(after)
}
