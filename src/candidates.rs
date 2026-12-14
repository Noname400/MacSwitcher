//! Extra evidence for the last word only. Never persist typed text.
use crate::phrase::{CharMap, Dictionary, PhrasePlan, SpellingGuess};
use crate::spelling::command_line;
use crate::text::{Change, EditKind, Text, all, english, lower, russian, tokens, upper_char};
use crate::vocabulary::contains_russian;
use std::sync::OnceLock;

// Strip equal runs before branching. The recursion spends at most two edits.
fn within(mut a: &[u16], mut b: &[u16], left: usize) -> bool {
    if a.len().abs_diff(b.len()) > left {
        return false;
    }
    if left == 0 {
        return a == b;
    }
    while !a.is_empty() && a.first() == b.first() {
        a = &a[1..];
        b = &b[1..];
    }
    if a.is_empty() || b.is_empty() {
        return a.len() + b.len() <= left;
    }
    within(&a[1..], &b[1..], left - 1)
        || (a.len() > 1 && b.len() > 1 && a[0] == b[1] && a[1] == b[0] && within(&a[2..], &b[2..], left - 1))
        || within(&a[1..], b, left - 1)
        || within(a, &b[1..], left - 1)
}

fn two_edits(word: &[u16]) -> Text {
    if !(9..=20).contains(&word.len()) || word.windows(3).any(|w| w[0] == w[1] && w[1] == w[2]) {
        return Text::new();
    }
    let mut found = None;
    for &candidate in crate::vocabulary::same_prefix(word) {
        if within(&word[2..], &candidate[2..], 2) {
            // Never override an ambiguous or rejected closer match.
            if found.is_some() || within(word, candidate, 1) {
                return Text::new();
            }
            found = Some(candidate);
        }
    }
    found.unwrap_or_default().to_vec()
}

fn contracted(mut text: Text) -> Text {
    text.dedup();
    text
}

// Collapse runs only for lookup, not for the text we deliver to the editor.
pub(crate) fn expressive(folded: &[u16]) -> bool {
    if !folded.windows(3).any(|w| w[0] == w[1] && w[1] == w[2]) {
        return false;
    }
    static BASES: OnceLock<Dictionary> = OnceLock::new();
    let bases = BASES.get_or_init(|| {
        include_str!("../Resources/expressions.txt")
            .split_whitespace()
            .map(|s| contracted(s.encode_utf16().collect()))
            .collect()
    });
    bases.contains(&contracted(folded.to_vec()))
}

/// A bounded preference, not a transcript. A language change can reverse it.
#[derive(Default)]
pub struct LanguageProfile(isize);

impl LanguageProfile {
    pub fn restore(value: isize) -> Self {
        Self(value.clamp(-48, 48))
    }

    pub fn balance(&self) -> isize {
        self.0
    }

    pub fn observe(&mut self, line: &[u16], words: &Dictionary, tools: &Dictionary) {
        if command_line(line) {
            return;
        }
        let Some(token) = tokens(line, false).pop() else {
            return;
        };
        let w = &token.folded;
        if w.len() < 3 || token.has_internal_capitals() || tools.contains(w) || !words.contains(w) {
            return;
        }
        if all(w, russian) {
            self.0 = (self.0 + 1).min(48);
        } else if all(w, english) {
            self.0 = (self.0 - 1).max(-48);
        }
    }
}

pub struct Candidates<'a> {
    pub map: &'a CharMap,
    pub words: &'a Dictionary,
    pub tools: &'a Dictionary,
    pub personal: &'a Dictionary,
    pub known_form: &'a dyn Fn(&[u16]) -> bool,
}

impl Candidates<'_> {
    fn known(&self, word: &[u16]) -> bool {
        self.words.contains(word) || contains_russian(word)
    }

    // Only use a clear majority of recent recognised words, never key counts:
    // a long identifier or an elongated interjection shouldn't change language.
    fn dominant_russian(&self, prefix: &[u16], profile: &LanguageProfile) -> Option<bool> {
        let mut ru = 0;
        let mut en = 0;
        for token in tokens(prefix, false).iter().rev().take(12) {
            let w = &token.folded;
            if w.len() < 2 || token.has_internal_capitals() || self.tools.contains(w) || !self.known(w) {
                continue;
            }
            if all(w, russian) {
                ru += 1;
            } else if all(w, english) {
                en += 1;
            }
        }
        if ru == 2 && en == 0 && profile.balance() >= 16 {
            return Some(true);
        }
        if en == 2 && ru == 0 && profile.balance() <= -16 {
            return Some(false);
        }
        if ru >= 3 && ru >= 2 * en {
            Some(true)
        } else if en >= 3 && en >= 2 * ru {
            Some(false)
        } else {
            None
        }
    }

    /// Run after exact edits so a length-changing spelling correction never
    /// shifts the source offsets of punctuation, glossary or layout changes.
    pub fn complete(&self, line: &[u16], plan: &mut PhrasePlan, guess: &SpellingGuess<'_>) {
        self.complete_with_profile(line, plan, guess, &LanguageProfile::default());
    }

    pub fn complete_with_profile(
        &self,
        line: &[u16],
        plan: &mut PhrasePlan,
        guess: &SpellingGuess<'_>,
        profile: &LanguageProfile,
    ) {
        let Some(word) = tokens(line, false).pop() else {
            return;
        };
        let source = &word.folded;
        if !(5..=24).contains(&source.len())
            || word.has_internal_capitals()
            || !(all(source, english) || all(source, russian))
            || self.known(source)
            || self.personal.contains(source)
            || expressive(source)
            || word.end() > plan.terms.pending
            || plan
                .layout
                .iter()
                .chain(&plan.terms.edits)
                .any(|e| e.end() > word.start)
            || command_line(line)
        {
            return;
        }
        let Some(ru) = self.dominant_russian(&line[..word.start], profile) else {
            return;
        };
        if (self.known_form)(source) {
            return;
        }
        if ru == all(source, russian) {
            let mut target = two_edits(source);
            if !target.is_empty() && !self.personal.contains(&target) && !self.tools.contains(&target) {
                if word.raw[0] != source[0] {
                    target[0] = upper_char(target[0]);
                }
                plan.terms.edits.push(Change::new(
                    word.start,
                    word.raw.to_vec(),
                    target,
                    EditKind::Correction,
                ));
            }
            return;
        }
        let Some(decoded) = word
            .raw
            .iter()
            .map(|key| self.map.get(key).copied())
            .collect::<Option<Text>>()
        else {
            return;
        };
        let folded = lower(&decoded);
        if !all(&folded, if ru { russian } else { english })
            || self.known(&folded)
            || (self.known_form)(&folded)
        {
            return;
        }
        let mut target = if expressive(&folded) {
            decoded.clone()
        } else {
            let one = guess(&decoded);
            if one.is_empty() { two_edits(&folded) } else { one }
        };
        if target.is_empty() || self.tools.contains(&target) || self.personal.contains(&target) {
            return;
        }
        if decoded[0] != folded[0] {
            target[0] = upper_char(target[0]);
        }
        let mut edit = Change::new(word.start, word.raw.to_vec(), target, EditKind::Correction);
        edit.rule_from = word.raw.to_vec();
        edit.rule_to = decoded;
        plan.terms.edits.push(edit);
    }
}
