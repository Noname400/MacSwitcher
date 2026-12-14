//! Conservative, one-edit suggestions over the existing dictionaries.
use crate::phrase::Dictionary;
use crate::text::{Text, all, english, lower, russian};
use crate::vocabulary::{contains_russian, rank};

/// A pasted or typed shell command may also be inside a regular text editor.
pub fn command_line(line: &[u16]) -> bool {
    let mut fields = line.split(|&c| c <= 32).filter(|word| !word.is_empty());
    let Some(first) = fields.next() else { return false };
    if fields.next().is_none() {
        return false;
    }
    const COMMANDS: &str =
        "$ sudo git ssh cargo rustc npm npx pnpm docker kubectl curl cd ls rm cp mv bash zsh tmux";
    first.contains(&(b'/' as u16))
        || COMMANDS
            .split_ascii_whitespace()
            .any(|cmd| first.iter().copied().eq(cmd.encode_utf16()))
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
            || (stem[stem.len() - 1] == stem[stem.len() - 2] && words.contains(&stem[..stem.len() - 1]))
        {
            return true;
        }
    }
    false
}

#[derive(Default)]
struct Choice {
    best: Text,
    score: u32,
    runner_up: u32,
}

impl Choice {
    fn consider(&mut self, form: &[u16], bonus: u32) {
        // A fourfold frequency advantage is needed to resolve equal-cost edits.
        let frequency = rank(form).map_or(0, |n| 16 - n.clamp(1, 65535).ilog2());
        let score = 1 + frequency + bonus;
        if score > self.score {
            if self.best != form {
                self.runner_up = self.score;
                self.best.clear();
                self.best.extend_from_slice(form);
            }
            self.score = score;
        } else if self.best != form {
            self.runner_up = self.runner_up.max(score);
        }
    }

    fn finish(self) -> Text {
        if self.runner_up == 0 || self.score >= self.runner_up + 2 {
            self.best
        } else {
            Text::new()
        }
    }
}

pub fn spelling_suggestion(word: &[u16], words: &Dictionary, lemma: &dyn Fn(&[u16]) -> Option<Text>) -> Text {
    let mut candidate = lower(word);
    let latin = all(&candidate, english);
    let known = |text: &[u16]| words.contains(text) || (!latin && contains_russian(text));
    if !(4..=24).contains(&candidate.len())
        || (!latin && !all(&candidate, russian))
        || word[1..] != candidate[1..]
        || crate::candidates::expressive(&candidate)
        || known(&candidate)
    {
        return Text::new();
    }
    // Short words are too ambiguous for broad search. Only accept чу/щу
    // after validating the actual word, not a blanket letter substitution.
    if candidate.len() == 4 {
        if matches!(candidate[2], 0x447 | 0x449) && candidate[3] == 'ю' as u16 {
            candidate[3] = 'у' as u16;
            if known(&candidate) {
                return candidate;
            }
        }
        return Text::new();
    }
    if lemma(&candidate).is_some() {
        return Text::new();
    }

    // Prefer a unique adjacent swap or doubled letter. Include inflected
    // Russian forms even if they have no frequency rank.
    let mut found: Option<Text> = None;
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
    for i in 0..candidate.len() {
        let letter = candidate[i];
        if i > 0 && candidate[i - 1] == letter {
            candidate.remove(i);
            if !consider(&candidate) {
                return Text::new();
            }
            candidate.insert(i, letter);
        } else {
            if i > 0 {
                candidate.swap(i - 1, i);
                if !consider(&candidate) {
                    return Text::new();
                }
                candidate.swap(i - 1, i);
            }
            candidate.insert(i, letter);
            if !consider(&candidate) {
                return Text::new();
            }
            candidate.remove(i);
        }
    }
    let mut choice = Choice::default();
    if let Some(form) = found {
        if latin || words.contains(&form) {
            return form;
        }
        // A rare indexed form (привт → притв) must not hide a common word.
        choice.consider(&form, 2);
    }

    // Keep the wider search bounded: common words for arbitrary substitutions
    // and insertions, plus long inflected forms for an accidental extra key.
    let alphabet = if latin {
        "abcdefghijklmnopqrstuvwxyz"
    } else {
        "абвгдеёжзийклмнопрстуфхцчшщъыьэюя"
    };
    for i in 0..=candidate.len() {
        if i < candidate.len() {
            let original = candidate.remove(i);
            if words.contains(candidate.as_slice()) || (word.len() >= 8 && known(&candidate)) {
                choice.consider(&candidate, 0);
            }
            candidate.insert(i, original);
            for letter in alphabet.encode_utf16() {
                candidate[i] = letter;
                if words.contains(candidate.as_slice()) {
                    let sibilant = original == 'з' as u16 && letter == 'с' as u16 && i == 0;
                    choice.consider(&candidate, if sibilant { 2 } else { 0 });
                }
            }
            candidate[i] = original;
        }
        candidate.insert(i, 0);
        for letter in alphabet.encode_utf16() {
            candidate[i] = letter;
            if words.contains(candidate.as_slice()) {
                choice.consider(&candidate, 1);
            }
        }
        candidate.remove(i);
    }
    choice.finish()
}
