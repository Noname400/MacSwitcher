use crate::text::{
    CLAUSE_MARKS, Edit, SPACE, Text, Token, all, english, equals, in_chars, joined, lower, russian,
    space_between, tokens, upper_char,
};
use crate::vocabulary::{contains_russian, rank};

#[repr(u8)]
#[derive(Clone, Copy)]
pub enum Dictionary {
    Words = 0,
    Tools = 1,
    Typos = 2,
    Personal = 3,
    Forms = 4,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Rule {
    Unknown,
    Convert,
    Keep,
}

// ---------------------------------------------------------------------------
// Weighted decision.
//
// Every word has two readings: as typed, and as the same keys on the other
// layout. Each reading gets a weight from how common the word is, and the
// word is converted when the other reading wins by a clear margin:
//
//     alternate - original + unknown_original + context >= THRESHOLD
//
// First contour: frequency lists, the personal dictionary and exact rules.
// Second contour, asked only when the lists do not know a reading: word forms
// (`Dictionary::Forms`, the system lemmatizer) and the Russian form index.
// A word that stays undecided is evaluated again when its neighbours arrive.
// ---------------------------------------------------------------------------

/// Margin the other reading needs before a word is rewritten.
const THRESHOLD: f32 = 6.0;
/// Terminals and code editors: one- and two-letter tokens are commands,
/// variables and flags there, so reading them as Russian needs more evidence.
const STRICT_SHORT: f32 = 4.0;
/// A capital single letter is more often a name, a key or a grade.
const UPPER_SINGLE: f32 = 2.0;
/// A string of three or more letters that is not a word as typed.
const UNKNOWN_ORIGINAL: f32 = 4.5;
/// A neighbour typed on the same layout that was (or was not) a mistake.
const NEAR: f32 = 4.0;
const FAR: f32 = 2.0;
/// Code, flags and tool names weigh more than prose: this is a command line.
const FIXED_FACTOR: f32 = 2.0;
/// A neighbour already written in the language of the other reading.
const TARGET_NEIGHBOUR: f32 = 2.0;
/// A short token right after a word in the other script: the layout may have
/// been switched on purpose for it («нажми f потом»). Mild, because the
/// switch may also be our own, after a glossary term («деплой b» is «и»).
const DELIBERATE_SWITCH: f32 = 2.0;
/// A single letter glued to punctuation, or one that looks the same in both
/// scripts (c / с), is never decided without context.
const NOT_A_WORD: f32 = 6.0;

const PERSONAL: f32 = 10.0;
const EXACT_RULE: f32 = 8.0;
/// A list word without a rank (dictionaries supplied by a caller).
const UNRANKED: f32 = 6.0;
/// Second contour: an inflected form whose base word is known.
const KNOWN_FORM: f32 = 3.0;
/// Second contour: present in the form index only. Needs support.
const INDEXED_FORM: f32 = 1.0;
/// How far a clearly valid neighbour must lead to count as "typed right".
const CLEAR_LEAD: f32 = 3.0;

/// 16 for the most common word, 8 for rank 256, never below a rare word's 3.
/// Technical terms weigh 10.
fn frequency(word: &[u16]) -> f32 {
    match rank(word) {
        Some(rank) => (16.0 - (rank.max(1) as f32).log2()).max(KNOWN_FORM),
        None => UNRANKED,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Cyrillic,
}

fn script(folded: &[u16]) -> Option<Script> {
    let latin = folded.iter().any(|&c| english(c));
    let cyrillic = folded.iter().any(|&c| russian(c));
    match (latin, cyrillic) {
        (true, false) => Some(Script::Latin),
        (false, true) => Some(Script::Cyrillic),
        _ => None,
    }
}

// Compare the two readings of the physical key, not the key name. A
// visually identical letter carries no evidence of a layout error by itself.
fn lookalike(original: u16, alternate: u16) -> bool {
    "aceopxy"
        .encode_utf16()
        .zip("асеорху".encode_utf16())
        .any(|(en, ru)| (original, alternate) == (en, ru) || (original, alternate) == (ru, en))
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum State {
    /// Punctuation, numbers, mixed tokens: neither evidence nor a barrier.
    #[default]
    Transparent,
    /// Stays as typed: a tool name, code, a flag, a protected rule.
    Fixed,
    /// Has a reading on the other layout.
    Open,
}

#[derive(Default)]
struct Candidate {
    state: State,
    script: Option<Script>,
    alternate: Text,
    folded: Text,
    original_weight: f32,
    alternate_weight: f32,
    /// Margin without context.
    solo: f32,
    threshold: f32,
    forced: bool,
    /// A tool name: a noun of either language («в tmux», `git b`).
    tool: bool,
    /// Never decided alone: a lone letter in a terminal waits for a neighbour.
    needs_support: bool,
    convert: bool,
}

impl Candidate {
    /// Short or valid as typed: neighbours typed correctly can hold it back.
    fn ambiguous(&self) -> bool {
        self.original_weight >= KNOWN_FORM || self.folded.len() <= 2
    }

    fn typed_right(&self) -> bool {
        !self.convert
            && (self.state == State::Fixed
                || (self.state == State::Open && self.original_weight - self.alternate_weight >= CLEAR_LEAD))
    }

    fn stays_valid(&self) -> bool {
        !self.convert && (self.state == State::Fixed || self.original_weight > 0.0)
    }
}

const ABBREVIATIONS: &[&str] = &["ai", "ci", "io", "ip", "ml", "pr", "qa", "ui", "ux"];

/// Punctuation that `tokens` trims from the edges of a word. On the other
/// layout several of these keys are letters (`.` is ю, `,` is б, `;` is ж).
const EDGE_MARKS: &str = "«“(\\\"»”)'";

/// A word typed on the wrong layout keeps the edge keys that are letters
/// there: `ltkf.` is «делаю», not «дела.». Take the widest reading that is a
/// known Russian word and leave words that are valid as typed alone.
fn widen_letter_keys<'a>(
    line: &'a [u16],
    token: &mut Token<'a>,
    map: &impl Fn(u16) -> Option<u16>,
    contains: &impl Fn(Dictionary, &[u16]) -> bool,
) {
    if token.raw.is_empty() {
        return;
    }
    // A word that would be converted anyway (`lf` is «да») was typed on the
    // wrong layout, so the key after it was a letter too: `lf.` is «даю».
    let converts_anyway = contains(Dictionary::Words, &token.folded)
        && token
            .raw
            .iter()
            .copied()
            .map(map)
            .collect::<Option<Text>>()
            .map(|alternate| lower(&alternate))
            .is_some_and(|alternate| {
                contains(Dictionary::Words, &alternate)
                    && frequency(&alternate) - frequency(&token.folded) >= THRESHOLD
            });
    if (contains(Dictionary::Words, &token.folded) && !converts_anyway)
        || contains(Dictionary::Tools, &token.folded)
        || contains(Dictionary::Personal, &token.folded)
        || contains(Dictionary::Forms, &token.folded)
        || contains_russian(&token.folded)
    {
        return;
    }
    let (start, end) = (token.start, token.end());
    let mut low = start;
    while low > 0 && line[low - 1] > SPACE {
        low -= 1;
    }
    let mut high = end;
    while high < line.len() && line[high] > SPACE {
        high += 1;
    }
    for to in (end..=high).rev() {
        for from in low..=start {
            if from == start && to == end {
                return;
            }
            let Some(alternate) = line[from..to].iter().copied().map(map).collect::<Option<Text>>() else {
                continue;
            };
            let folded = lower(&alternate);
            let known = contains(Dictionary::Words, &folded)
                || contains(Dictionary::Typos, &folded)
                || contains(Dictionary::Personal, &folded)
                || (folded.len() >= 5 && (contains_russian(&folded) || contains(Dictionary::Forms, &folded)));
            if all(&folded, russian) && known {
                let raw = &line[from..to];
                *token = Token {
                    start: from,
                    raw,
                    folded: lower(raw),
                };
                return;
            }
        }
    }
}

pub fn changes<'a>(
    line: &'a [u16],
    map: impl Fn(u16) -> Option<u16>,
    contains: impl Fn(Dictionary, &[u16]) -> bool,
    rule: impl Fn(&[u16], &[u16]) -> Rule,
    strict: bool,
) -> Vec<Edit<'a>> {
    let mut words = tokens(line, false);
    for token in &mut words {
        widen_letter_keys(line, token, &map, &contains);
    }

    let original_weight = |folded: &[u16]| {
        if contains(Dictionary::Personal, folded) {
            PERSONAL
        } else if contains(Dictionary::Words, folded) {
            frequency(folded)
        } else if contains(Dictionary::Forms, folded) {
            KNOWN_FORM
        } else if contains_russian(folded) {
            // Valid, but rare enough to be missing from the frequency list.
            INDEXED_FORM
        } else {
            0.0
        }
    };
    let alternate_weight = |folded: &[u16]| {
        if contains(Dictionary::Personal, folded) {
            PERSONAL
        } else if contains(Dictionary::Typos, folded) {
            EXACT_RULE
        } else if contains(Dictionary::Words, folded) {
            frequency(folded)
        } else if folded.len() < 5 {
            0.0
        } else if contains(Dictionary::Forms, folded) {
            KNOWN_FORM
        } else if contains_russian(folded) {
            INDEXED_FORM
        } else {
            0.0
        }
    };

    let mut candidates: Vec<Candidate> = Vec::with_capacity(words.len());
    for (index, token) in words.iter().enumerate() {
        let mut candidate = Candidate {
            script: script(&token.folded),
            ..Candidate::default()
        };
        if token.raw.is_empty() {
            // Code, flags and paths are fixed context; bare punctuation is not.
            let mut low = token.start.min(line.len());
            while low > 0 && line[low - 1] > SPACE {
                low -= 1;
            }
            let mut high = token.start.min(line.len());
            while high < line.len() && line[high] > SPACE {
                high += 1;
            }
            let wordlike = line[low..high]
                .iter()
                .any(|&c| char::from_u32(u32::from(c)).is_some_and(char::is_alphanumeric));
            if wordlike {
                candidate.state = State::Fixed;
                candidate.script = script(&lower(&line[low..high]));
            }
            candidates.push(candidate);
            continue;
        }
        if crate::candidates::expressive(&token.folded) {
            candidates.push(candidate);
            continue;
        }
        if contains(Dictionary::Tools, &token.folded) {
            candidate.state = State::Fixed;
            candidate.tool = true;
            candidates.push(candidate);
            continue;
        }
        candidate.original_weight = original_weight(&token.folded);
        let valid_as_typed = if candidate.original_weight > 0.0 {
            State::Fixed
        } else {
            State::Transparent
        };
        if token.has_internal_capitals() {
            candidates.push(candidate);
            continue;
        }
        let Some(alternate) = token.raw.iter().copied().map(&map).collect::<Option<Text>>() else {
            candidate.state = valid_as_typed;
            candidates.push(candidate);
            continue;
        };
        let mut folded = lower(&alternate);
        if candidate.original_weight == 0.0 && all(&token.folded, russian) {
            // Typed ю б ж э decode to sentence punctuation after an English
            // word: `руддщю` is `hello.`.
            let marks = |c: &u16| in_chars(*c, EDGE_MARKS) || in_chars(*c, CLAUSE_MARKS);
            let lead = folded.iter().take_while(|c| marks(c)).count();
            let trail = folded[lead..].iter().rev().take_while(|c| marks(c)).count();
            if lead + trail > 0 && lead + trail < folded.len() {
                folded = folded[lead..folded.len() - trail].to_vec();
            }
        }
        let is_russian = all(&folded, russian);
        let is_english = all(&folded, english);
        if !is_russian && !is_english {
            candidate.state = valid_as_typed;
            candidates.push(candidate);
            continue;
        }
        let policy = rule(token.raw, &alternate);
        if policy == Rule::Keep {
            candidate.state = State::Fixed;
            candidates.push(candidate);
            continue;
        }
        candidate.state = State::Open;
        let original_known = candidate.original_weight > 0.0;
        candidate.alternate_weight = alternate_weight(&folded);
        if candidate.alternate_weight == 0.0 && folded.len() >= 3 && !original_known && index > 0 {
            // An exact rule may span the previous word.
            let previous = &words[index - 1];
            let before = &candidates[index - 1];
            if space_between(line, previous, token) {
                let context = if before.state == State::Open && before.alternate_weight > 0.0 {
                    &before.folded
                } else {
                    &previous.folded
                };
                if contains(Dictionary::Typos, &joined(context, &folded)) {
                    candidate.alternate_weight = EXACT_RULE;
                }
            }
        }
        let lower_case = token.raw == token.folded;
        let abbreviation = is_english
            && all(&token.folded, russian)
            && lower_case
            && token.raw.len() == 2
            && !original_known
            && ABBREVIATIONS.iter().any(|abbr| equals(&folded, abbr))
            && (in_chars(token.raw[0], "ьъ")
                || token.raw.iter().all(|&c| in_chars(c, "бвгджзйклмнпрстфхцчшщ")));
        candidate.forced = policy == Rule::Convert || abbreviation;

        let length = folded.len();
        candidate.solo = candidate.alternate_weight - candidate.original_weight;
        if !original_known && length >= 3 {
            candidate.solo += UNKNOWN_ORIGINAL;
        }

        candidate.threshold = THRESHOLD;
        if strict && is_russian && length <= 2 {
            candidate.threshold += STRICT_SHORT;
            candidate.needs_support = length == 1;
        }
        if length == 1 {
            if !lower_case {
                candidate.threshold += UPPER_SINGLE;
                // «Я» opens a sentence; inside one a capital letter is a
                // name, a key or a variable.
                let opens_sentence = line[..token.start]
                    .iter()
                    .rev()
                    .copied()
                    .find(|&c| c > SPACE)
                    .is_none_or(|c| in_chars(c, ".!?…"));
                if !opens_sentence {
                    candidate.solo -= NOT_A_WORD;
                }
            }
            let glued = line.get(token.end()).is_some_and(|&c| c > SPACE)
                || (token.start > 0 && line[token.start - 1] > SPACE);
            if glued || lookalike(token.folded[0], folded[0]) {
                candidate.solo -= NOT_A_WORD;
            }
        }
        candidate.alternate = if abbreviation {
            alternate.into_iter().map(upper_char).collect()
        } else {
            alternate
        };
        candidate.folded = folded;
        candidates.push(candidate);
    }

    // Context: neighbours on the same layout share its fate; a neighbour in
    // the other script is either the sentence's language or a deliberate switch.
    let solid: Vec<usize> = (0..candidates.len())
        .filter(|&index| candidates[index].state != State::Transparent)
        .collect();
    let clause_between = |left: usize, right: usize| {
        line[words[left].end()..words[right].start]
            .iter()
            .any(|&c| in_chars(c, CLAUSE_MARKS))
    };
    // Short Latin identifiers after English (`git checkout gei`) need
    // Russian support. Reconsider them on the next word boundary.
    for pair in solid.windows(2) {
        let (at, index) = (pair[0], pair[1]);
        let me = &candidates[index];
        if me.folded.len() == 3
            && me.script == Some(Script::Latin)
            && me.original_weight == 0.0
            && me.alternate_weight <= PERSONAL
            && candidates[at].script == me.script
            && candidates[at].typed_right()
            && !words[at].raw.is_empty()
            && !clause_between(at, index)
        {
            candidates[index].solo = me.solo.min(THRESHOLD - 1.0);
        }
    }
    let context = |candidates: &[Candidate], place: usize| -> f32 {
        let index = solid[place];
        let me = &candidates[index];
        let mut total = 0.0;
        for (offset, weight) in [(1isize, NEAR), (-1, NEAR), (2, FAR), (-2, FAR)] {
            let Some(&at) = place
                .checked_add_signed(offset)
                .and_then(|neighbour| solid.get(neighbour))
            else {
                continue;
            };
            let neighbour = &candidates[at];
            let same_layout = neighbour.script.is_none() || neighbour.script == me.script;
            if same_layout {
                if neighbour.convert {
                    total += weight;
                } else if neighbour.typed_right() && me.ambiguous() {
                    // A command before the word makes this a command line.
                    // A tool name after it is just a noun: «в tmux».
                    total -= match (neighbour.state, offset < 0) {
                        (State::Fixed, true) => weight * FIXED_FACTOR,
                        (State::Fixed, false) if neighbour.tool => 0.0,
                        _ => weight,
                    };
                }
            } else if neighbour.stays_valid() {
                if me.folded.len() >= 3 {
                    if offset.abs() == 1 {
                        total += TARGET_NEIGHBOUR;
                    }
                } else if offset == -1 && !clause_between(at, index) {
                    // A short token can bridge a word already corrected on Space
                    // and the next wrong-layout word. Require a clear lexical
                    // lead and uninterrupted prose on both sides.
                    let continued = !strict
                        && me.alternate_weight - me.original_weight >= CLEAR_LEAD
                        && words[index].raw == words[index].folded
                        && neighbour.script == script(&me.folded)
                        && !words[at].raw.is_empty()
                        && space_between(line, &words[at], &words[index])
                        && candidates.get(index + 1).is_some_and(|next| {
                            next.convert
                                && next.script == me.script
                                && next.folded.len() >= 3
                                && script(&next.folded) == neighbour.script
                                && space_between(line, &words[index], &words[index + 1])
                        });
                    total += if continued {
                        TARGET_NEIGHBOUR
                    } else {
                        -DELIBERATE_SWITCH
                    };
                }
            }
        }
        total
    };
    let decide = |candidate: &Candidate, context: f32| {
        candidate.state == State::Open
            && (candidate.forced
                || (candidate.alternate_weight > 0.0
                    && (!candidate.needs_support || context > 0.0)
                    && candidate.solo + context
                        >= if candidate.needs_support {
                            THRESHOLD
                        } else {
                            candidate.threshold
                        }))
    };
    for _ in 0..4 {
        let mut changed = false;
        for (place, &index) in solid.iter().enumerate() {
            if candidates[index].convert {
                continue;
            }
            let support = context(&candidates, place);
            if decide(&candidates[index], support) {
                candidates[index].convert = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut result = Vec::new();
    for (place, &index) in solid.iter().enumerate() {
        let candidate = &candidates[index];
        // A strong two-letter reading can start a pair (`yt z` → «не я»),
        // but in strict mode it must have support once neighbours are resolved.
        if !candidate.convert
            || (strict
                && !candidate.forced
                && candidate.folded.len() == 2
                && all(&candidate.folded, russian)
                && context(&candidates, place) <= 0.0)
        {
            continue;
        }
        let token = &words[index];
        let mut edit = Edit::literal(token.start, token.raw, candidate.alternate.clone());
        if candidate.forced || (candidate.folded.len() >= 3 && candidate.solo >= candidate.threshold) {
            edit.rule_source = token.raw.to_vec();
            edit.rule_target = candidate.alternate.clone();
        } else {
            // Contextual edits include the supporting word in their rule IDs.
            let support = [place.checked_add(1), place.checked_sub(1)]
                .into_iter()
                .flatten()
                .filter_map(|neighbour| solid.get(neighbour).copied())
                .find(|&at| {
                    candidates[at].convert || candidates[at].tool || candidates[at].script != candidate.script
                });
            match support {
                Some(at) if at > index => {
                    edit.rule_source = joined(token.raw, words[at].raw);
                    edit.rule_target = joined(&candidate.alternate, words[at].raw);
                }
                Some(at) => {
                    edit.rule_source = joined(words[at].raw, token.raw);
                    edit.rule_target = joined(words[at].raw, &candidate.alternate);
                }
                None => {
                    edit.rule_source = token.raw.to_vec();
                    edit.rule_target = candidate.alternate.clone();
                }
            }
            if rule(&edit.rule_source, &edit.rule_target) == Rule::Keep {
                continue;
            }
        }
        result.push(edit);
    }
    result
}
