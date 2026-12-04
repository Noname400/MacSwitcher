use crate::text::{
    Edit, SPACE, Text, all, english, equals, in_chars, joined, lower, russian, tokens, upper_char,
};
use crate::vocabulary::contains_russian;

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

#[derive(Default)]
struct Candidate {
    alternate: Text,
    folded: Text,
    strong: bool,
    supplemental: bool,
    weak: bool,
    leading_a: bool,
    russian: bool,
    tool: bool,
}

const SHORT_RUSSIAN: &[&str] = &[
    "в", "к", "с", "на", "не", "но", "по", "из", "за", "от", "до", "во", "мы", "ты", "он", "да",
];
const ABBREVIATIONS: &[&str] = &["ai", "ci", "io", "ip", "ml", "pr", "qa", "ui", "ux"];

pub fn changes<'a>(
    line: &'a [u16],
    map: impl Fn(u16) -> Option<u16>,
    contains: impl Fn(Dictionary, &[u16]) -> bool,
    rule: impl Fn(&[u16], &[u16]) -> Rule,
) -> Vec<Edit<'a>> {
    let words = tokens(line, false);
    let mut candidates: Vec<Candidate> = Vec::with_capacity(words.len());
    for (index, token) in words.iter().enumerate() {
        let mut candidate = Candidate {
            russian: all(&token.folded, russian),
            tool: contains(Dictionary::Tools, &token.folded),
            ..Candidate::default()
        };
        if token.raw.is_empty() || candidate.tool || token.has_internal_capitals() {
            candidates.push(candidate);
            continue;
        }
        let Some(alternate) = token
            .raw
            .iter()
            .copied()
            .map(&map)
            .collect::<Option<Text>>()
        else {
            candidates.push(candidate);
            continue;
        };
        let folded = lower(&alternate);
        let is_russian = all(&folded, russian);
        let is_english = all(&folded, english);
        if !is_russian && !is_english {
            candidates.push(candidate);
            continue;
        }
        let policy = rule(token.raw, &alternate);
        if policy == Rule::Keep {
            candidates.push(candidate);
            continue;
        }
        let original_known = contains(Dictionary::Words, &token.folded)
            || contains_russian(&token.folded)
            || contains(Dictionary::Forms, &token.folded);
        let mut known = contains(Dictionary::Words, &folded)
            || contains(Dictionary::Typos, &folded)
            || contains(Dictionary::Personal, &folded);
        if !known && folded.len() >= 3 && !original_known && index > 0 {
            let previous = &words[index - 1];
            let previous_candidate = &candidates[index - 1];
            if line[previous.end()..token.start]
                .iter()
                .all(|&c| c == SPACE)
            {
                let context = if previous_candidate.strong || previous_candidate.weak {
                    &previous_candidate.folded
                } else {
                    &previous.folded
                };
                known = contains(Dictionary::Typos, &joined(context, &folded));
            }
        }
        let lower_case = token.raw == token.folded;
        let abbreviation = is_english
            && candidate.russian
            && lower_case
            && token.raw.len() == 2
            && !original_known
            && !contains(Dictionary::Personal, &token.folded)
            && ABBREVIATIONS.iter().any(|abbr| equals(&folded, abbr))
            && (in_chars(token.raw[0], "ьъ")
                || token
                    .raw
                    .iter()
                    .all(|&c| in_chars(c, "бвгджзйклмнпрстфхцчшщ")));
        // A standalone Latin f is also a word. Read it as «а» only at the
        // beginning of a clause, once the following word supports Russian.
        candidate.leading_a = lower_case
            && equals(&folded, "а")
            && (index == 0
                || line[..token.start]
                    .iter()
                    .rev()
                    .copied()
                    .find(|&c| c > SPACE)
                    .is_some_and(|c| in_chars(c, ",;:.!?…")));
        candidate.weak = is_russian
            && ((SHORT_RUSSIAN.iter().any(|short| equals(&folded, short))
                && (!original_known || equals(&folded, "в") || equals(&folded, "с")))
                || (lower_case && (equals(&folded, "я") || equals(&folded, "и")))
                || candidate.leading_a);
        candidate.strong = policy == Rule::Convert
            || abbreviation
            || (folded.len() >= 3 && !original_known && known);
        candidate.supplemental = !candidate.strong
            && !original_known
            && folded.len() >= 5
            && (contains_russian(&folded) || contains(Dictionary::Forms, &folded));
        candidate.alternate = if abbreviation {
            alternate.into_iter().map(upper_char).collect()
        } else {
            alternate
        };
        candidate.folded = folded;
        candidates.push(candidate);
    }

    let mut result = Vec::new();
    for (index, token) in words.iter().enumerate() {
        let candidate = &candidates[index];
        if !candidate.strong && !candidate.supplemental && !candidate.weak {
            continue;
        }
        let mut edit = Edit::literal(token.start, token.raw, candidate.alternate.clone());
        if candidate.strong {
            edit.rule_source = token.raw.to_vec();
            edit.rule_target = candidate.alternate.clone();
        } else {
            // Contextual edits include the supporting word in their rule IDs.
            let nearby = [index.checked_add(1), index.checked_sub(1)]
                .into_iter()
                .flatten()
                .find(|&at| {
                    let Some(neighbor) = candidates.get(at) else {
                        return false;
                    };
                    if candidate.leading_a && (at < index || words[at].raw.len() < 2) {
                        return false;
                    }
                    if candidate.supplemental || candidate.leading_a {
                        let (left, right) = if at < index {
                            (&words[at], token)
                        } else {
                            (token, &words[at])
                        };
                        let adjacent = line[left.end()..right.start].iter().all(|&c| c == SPACE);
                        let language = if all(&candidate.folded, russian) {
                            russian
                        } else {
                            english
                        };
                        return adjacent
                            && ((neighbor.strong && all(&neighbor.folded, language))
                                || (all(&words[at].folded, language)
                                    && contains(Dictionary::Words, &words[at].folded)));
                    }
                    let decoded_russian = neighbor.strong && all(&neighbor.folded, russian);
                    neighbor.russian
                        || decoded_russian
                        || (at > index && neighbor.tool && equals(&candidate.folded, "в"))
                });
            let Some(neighbor) = nearby else { continue };
            let neighbor = &words[neighbor];
            if neighbor.start > token.start {
                edit.rule_source = joined(token.raw, neighbor.raw);
                edit.rule_target = joined(&candidate.alternate, neighbor.raw);
            } else {
                edit.rule_source = joined(neighbor.raw, token.raw);
                edit.rule_target = joined(neighbor.raw, &candidate.alternate);
            }
            if rule(&edit.rule_source, &edit.rule_target) == Rule::Keep {
                continue;
            }
        }
        result.push(edit);
    }
    result
}
