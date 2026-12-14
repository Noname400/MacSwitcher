use crate::text::{
    Edit, SPACE, Text, Token, all, english, equals, in_chars, lower, lower_char, russian, tokens, upper_char,
};

pub fn glossary<'a>(
    line: &'a [u16],
    typing: bool,
    lookup: impl Fn(&[u16]) -> (Option<Text>, bool),
) -> (Vec<Edit<'a>>, Option<usize>) {
    let list = tokens(line, true);
    let mut edits = Vec::new();
    let mut index = 0;
    while let Some(first) = list.get(index) {
        let mut key = Text::new();
        let mut best = None;
        for (next, word) in list.iter().enumerate().skip(index) {
            if word.raw.is_empty() {
                break;
            }
            if next > index {
                if line[list[next - 1].end()..word.start].iter().any(|&c| c != SPACE) {
                    break;
                }
                key.push(SPACE);
            }
            key.extend_from_slice(&word.folded);
            let (literal, has_longer) = lookup(&key);
            if let Some(target) = literal {
                best = Some((next + 1, word.end(), target));
            }
            if !has_longer {
                break;
            }
            if typing && word.end() == line.len() {
                return (edits, Some(first.start));
            }
        }
        if let Some((next, end, target)) = best {
            edits.push(Edit::literal(first.start, &line[first.start..end], target));
            index = next;
        } else {
            index += 1;
        }
    }
    (edits, None)
}

pub fn corrections<'a>(
    line: &'a [u16],
    lookup: impl Fn(&[u16]) -> Option<Text>,
    guess: impl Fn(&[u16]) -> Option<Text>,
) -> Vec<Edit<'a>> {
    let list = tokens(line, false);
    let mut edits = Vec::new();
    let mut index = 0;
    while let Some(word) = list.get(index) {
        if word.raw.is_empty() || word.has_internal_capitals() {
            index += 1;
            continue;
        }
        let end = list.len().min(index + 3);
        let matching_rule = (index..end).rev().find_map(|last| {
            let tail = &list[last];
            if tail.raw.is_empty() {
                return None;
            }
            let source = &line[word.start..tail.end()];
            lookup(&lower(source)).map(|replacement| (last, source, replacement))
        });
        let (last, source, existing) = matching_rule.unwrap_or_else(|| (index, word.raw, Vec::new()));
        let mut replacement = existing;
        if replacement.is_empty()
            && word.raw.len() > 2
            && (all(&word.folded, russian) || all(&word.folded, english))
        {
            replacement = guess(word.raw).unwrap_or_default();
        }
        if let Some(first) = replacement.first_mut() {
            if word.raw[0] != word.folded[0] {
                *first = upper_char(*first);
            }
            if replacement != source {
                edits.push(Edit::literal(word.start, source, replacement));
            }
        }
        index = last + 1;
    }
    edits
}

fn prose_letter(c: u16) -> bool {
    let c = lower_char(c);
    russian(c) || english(c)
}

pub fn punctuation(line: &[u16]) -> Vec<Edit<'_>> {
    let mut edits = Vec::new();
    if line.windows(2).any(|pair| pair == [SPACE, SPACE]) {
        for pair in tokens(line, false).windows(2) {
            let (left, right) = (&pair[0], &pair[1]);
            if right.start == left.end() + 2
                && all(&left.folded, russian)
                && all(&right.folded, russian)
                && space_between(line, left, right)
            {
                edits.push(Edit::literal(
                    left.end(),
                    &line[left.end()..right.start],
                    vec![SPACE],
                ));
            }
        }
    }
    let mut code = false;
    for (index, &mark) in line.iter().enumerate() {
        if mark == u16::from(b'`') {
            code = !code;
        }
        if code || !in_chars(mark, ",.!?:;") {
            continue;
        }
        let left = line[..index]
            .iter()
            .rposition(|&c| c != SPACE)
            .map_or(0, |at| at + 1);
        if left == 0 || !prose_letter(line[left - 1]) {
            continue;
        }
        let start = line[..left]
            .iter()
            .rposition(|&c| c <= SPACE)
            .map_or(0, |at| at + 1);
        let end = line[index + 1..]
            .iter()
            .position(|&c| c <= SPACE)
            .map_or(line.len(), |at| index + 1 + at);
        let chunk = &line[start..end];
        if chunk.first() == Some(&(b'-' as u16))
            || chunk.iter().any(|&c| in_chars(c, "/\\_=@#$|`()[]{}<>+*&%"))
            || chunk
                .windows(3)
                .any(|p| p[1] == b'.' as u16 && prose_letter(p[0]) && prose_letter(p[2]))
        {
            continue;
        }
        let after = index + 1;
        let next = line[after..]
            .iter()
            .position(|&c| c != SPACE)
            .map(|offset| after + offset);
        let follows = next.is_some_and(|at| prose_letter(line[at]));
        // A compact pair such as a,b is also a common command argument.
        let initials = left - start == 1
            && end == after + 1
            && english(lower_char(line[start]))
            && english(lower_char(line[after]));
        let insert = next == Some(after)
            && follows
            && !initials
            && (in_chars(mark, ",!?") || (russian(lower_char(line[left - 1])) && in_chars(mark, ":;")));
        let collapse_to = next.filter(|&at| follows && at > after + 1);
        if left != index || insert || collapse_to.is_some() {
            let mut replacement = vec![mark];
            if insert || collapse_to.is_some() {
                replacement.push(SPACE);
            }
            edits.push(Edit::literal(
                left,
                &line[left..collapse_to.unwrap_or(after)],
                replacement,
            ));
        }
    }
    edits.sort_by_key(|edit| edit.start);
    edits
}

fn space_between(line: &[u16], left: &Token<'_>, right: &Token<'_>) -> bool {
    let gap = &line[left.end()..right.start];
    !gap.is_empty() && gap.iter().all(|&c| c == SPACE)
}

fn short_predicate(word: &[u16]) -> bool {
    let stem = match word.split_last() {
        Some((&ending, stem)) if in_chars(ending, "аоы") => stem,
        _ => word,
    };
    ["сделан", "устроен", "собран", "настроен"]
        .iter()
        .any(|s| equals(stem, s))
}

pub fn clause_commas<'a>(line: &'a [u16], lemma: &dyn Fn(&[u16]) -> Option<Text>) -> Vec<Edit<'a>> {
    if !line.windows(3).any(|s| equals(s, "что") || equals(s, "как"))
        && !line.windows(4).any(|s| equals(s, "и вс"))
        && !line.windows(3).any(|s| equals(s, " а "))
    {
        return Vec::new();
    }
    let subject = |s: &[u16]| {
        ["я", "ты", "он", "она", "мы", "вы", "они", "это"]
            .iter()
            .any(|w| equals(s, w))
    };
    let list = tokens(line, true);
    let mut edits = Vec::new();
    let mut comma_after = |left: &Token<'_>, right: &Token<'_>| {
        edits.push(Edit::literal(
            left.end(),
            &line[left.end()..right.start],
            vec![b',' as u16, SPACE],
        ));
    };
    for window in list.windows(3) {
        let [verb, how, predicate] = window else {
            continue;
        };
        if equals(how.raw, "а")
            && equals(predicate.raw, "через")
            && verb.raw.len() >= 3
            && all(&verb.folded, russian)
            && space_between(line, verb, how)
            && space_between(line, how, predicate)
        {
            comma_after(verb, how);
        }
        if (equals(&verb.folded, "посмотри") || equals(&verb.folded, "посмотрите"))
            && !verb.has_internal_capitals()
            && equals(how.raw, "как")
            && short_predicate(&predicate.folded)
            && space_between(line, verb, how)
            && space_between(line, how, predicate)
        {
            comma_after(verb, how);
        }
    }
    // Distinguish two clauses from a shared subject, as in «сделан и всё же работает».
    for (index, window) in list.windows(5).enumerate().skip(1) {
        let [and, still, particle, who, verb] = window else {
            continue;
        };
        if !equals(and.raw, "и")
            || !(equals(still.raw, "всё") || equals(still.raw, "все"))
            || !equals(particle.raw, "же")
            || !(subject(&who.folded) || equals(&who.folded, "что-то"))
            || !["идёт", "идет", "идут", "пошло", "работает", "работают"]
                .iter()
                .any(|v| equals(&verb.folded, v))
            || !window.windows(2).all(|p| space_between(line, &p[0], &p[1]))
        {
            continue;
        }
        let previous = &list[index - 1];
        let mut clause = list[..=index]
            .windows(2)
            .rev()
            .take_while(|p| !p[0].raw.is_empty() && space_between(line, &p[0], &p[1]));
        if clause.any(|p| short_predicate(&p[0].folded)) {
            comma_after(previous, and);
        }
    }
    for clause in list.windows(4) {
        let [speaker, verb, that, who] = clause else {
            continue;
        };
        if !equals(that.raw, "что")
            || !subject(&who.folded)
            || !subject(&speaker.folded)
            || !all(&verb.folded, russian)
            || verb.has_internal_capitals()
            || !clause.windows(2).all(|p| space_between(line, &p[0], &p[1]))
        {
            continue;
        }
        let Some(base) = lemma(&verb.folded) else {
            continue;
        };
        if base != verb.folded
            && ["думать", "знать", "сказать", "считать", "видеть", "понимать"]
                .iter()
                .any(|word| equals(&base, word))
        {
            comma_after(verb, that);
        }
    }
    edits.sort_by_key(|e| e.start);
    edits
}
