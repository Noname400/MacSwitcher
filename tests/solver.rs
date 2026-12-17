//! The weighted layout solver: one language, the other, and both mixed.
//! A programmer forgets to switch the keyboard in every direction.
mod common;

use common::{resources, t};
use macswitcher_core::engine::Rule;
use macswitcher_core::phrase::{CharMap, Dictionary, apply_changes, layout_changes_with_forms};
use macswitcher_core::text::{Text, upper_char};
use macswitcher_core::vocabulary::WordLists;

fn char_map() -> CharMap {
    let en = t("qwertyuiop[]asdfghjkl;'zxcvbnm,.`");
    let ru = t("йцукенгшщзхъфывапролджэячсмитьбюё");
    let mut map = CharMap::new();
    for (a, b) in en.iter().zip(ru.iter()) {
        map.insert(*a, *b);
        map.insert(*b, *a);
        if upper_char(*a) != *a {
            map.insert(upper_char(*a), upper_char(*b));
            map.insert(upper_char(*b), upper_char(*a));
        }
    }
    map
}

struct Solver {
    data: WordLists,
    map: CharMap,
}

impl Solver {
    fn new() -> Self {
        Self {
            data: resources(),
            map: char_map(),
        }
    }

    fn solve(&self, line: &str, strict: bool) -> String {
        let line = t(line);
        let changes = layout_changes_with_forms(
            &line,
            &self.map,
            &self.data.words,
            &self.data.tools,
            &self.data.typos,
            &|_, _| Rule::Unknown,
            &Dictionary::new(),
            &|_| false,
            strict,
        );
        String::from_utf16_lossy(&apply_changes(&line, &changes))
    }

    /// The same keys on the other layout.
    fn mistype(&self, text: &str) -> Option<String> {
        let keys: Option<Text> = t(text)
            .iter()
            .map(|c| {
                if *c == b' ' as u16 {
                    Some(*c)
                } else {
                    self.map.get(c).copied()
                }
            })
            .collect();
        keys.map(|keys| String::from_utf16_lossy(&keys))
    }

    /// Every case must hold in prose fields and in terminals alike.
    fn everywhere(&self, cases: &[(&str, &str)]) {
        for (typed, expected) in cases {
            assert_eq!(self.solve(typed, false), *expected, "prose: {typed}");
            assert_eq!(self.solve(typed, true), *expected, "terminal: {typed}");
        }
    }

    fn kept_everywhere(&self, lines: &[&str]) {
        for line in lines {
            assert_eq!(self.solve(line, false), *line, "prose: {line}");
            assert_eq!(self.solve(line, true), *line, "terminal: {line}");
        }
    }
}

#[test]
fn russian_typed_on_the_english_layout() {
    let solver = Solver::new();
    solver.everywhere(&[
        ("ghbdtn", "привет"),
        ("Ghbdtn", "Привет"),
        ("ghbdtn vbh", "привет мир"),
        ("rfr ltkf", "как дела"),
        ("ghbdtn, rfr ltkf?", "привет, как дела?"),
        ("ltkf.", "делаю"),
        ("z k.,k.", "я люблю"),
        ("dc` [jhjij", "всё хорошо"),
        ("to` hfp", "ещё раз"),
        ("'nj ghfdlf", "это правда"),
        // Short words are decided by frequency, not by a list of exceptions.
        ("yt z", "не я"),
        ("e vtyz tcnm", "у меня есть"),
        ("j ytv", "о нем"),
        ("ds pyftnt", "вы знаете"),
        ("ye lfdfq", "ну давай"),
        ("nfr ,s", "так бы"),
        ("d 2 xfcf", "в 2 часа"),
        ("yf 5 vbyen", "на 5 минут"),
        ("f rfr", "а как"),
        ("f ntgthm ghbvth", "а теперь пример"),
        // Both readings are words: the neighbours decide.
        ("tot hfp", "еще раз"),
        ("z vj. herb", "я мою руки"),
    ]);
}

#[test]
fn english_typed_on_the_russian_layout() {
    let solver = Solver::new();
    solver.everywhere(&[
        ("руддщ", "hello"),
        ("Руддщ", "Hello"),
        ("руддщ цщкдв", "hello world"),
        ("руддщб цщкдвю", "hello, world."),
        ("ше шы ащк ьу", "it is for me"),
        ("ш дшлу ше", "i like it"),
        ("еру йгшсл икщцт ащч", "the quick brown fox"),
        ("зк", "PR"),
        ("гш гч йф ьд", "UI UX QA ML"),
    ]);
}

#[test]
fn text_in_the_right_layout_is_left_alone() {
    let solver = Solver::new();
    solver.kept_everywhere(&[
        "привет мир",
        "я думаю, что он прав",
        "а теперь пример",
        "в 2 часа",
        "5 шт по 10 руб",
        "и т д",
        "hello world",
        "it is ok",
        "i think so",
        "the quick brown fox",
        "her hands were cold",
        "here we go",
        "plan b",
        "vitamin c",
        "option d",
        "press f",
        "a b c",
    ]);
}

#[test]
fn a_programmer_mixes_both_languages() {
    let solver = Solver::new();
    // Forgot to switch to English for the command or the term.
    solver.everywhere(&[
        ("я использую пше згыр", "я использую git push"),
        ("сделай згыр в main", "сделай push в main"),
        ("нужен ауфегку", "нужен feature"),
        ("запусти сфкпщ еуые", "запусти cargo test"),
        ("ды -la", "ls -la"),
        ("св src", "cd src"),
        ("пше ыефегы", "git status"),
        ("кь -rf tmp", "rm -rf tmp"),
        ("ьм file", "mv file"),
        // Forgot to switch back to Russian after it.
        ("ghjdthm git status", "проверь git status"),
        ("ghjdthm deploy", "проверь deploy"),
        ("yflj gjxbybnm api", "надо починить api"),
    ]);
    // Deliberate mixing stays as it is.
    solver.kept_everywhere(&[
        "сделай git push в main",
        "проверь deploy на prod",
        "git status",
        "git commit -m fix",
        "git add f",
        "git checkout -b z",
        "find . -type f",
        "ls -la",
        "cd src",
        "if x",
        "id",
        "js",
        "vs",
        "tv",
        "нажми f потом",
        "нажми `f` потом",
        "параметр -f как",
        "user_id",
        "api/v1",
        "--force",
        "ghBdtN",
        "ABC",
        "https://example.com/ghbdtn",
    ]);
}

#[test]
fn a_single_letter_follows_the_weights_and_the_app() {
    let solver = Solver::new();
    // «а», «в», «и», «я», «у», «о» are among the most common Russian words;
    // the Latin letters on the same keys are not words at all.
    for (typed, expected) in [("f", "а"), ("d", "в"), ("b", "и"), ("z", "я"), ("Z", "Я")] {
        assert_eq!(solver.solve(typed, false), expected, "{typed}");
    }
    // In a terminal or a code editor a lone letter is a command, a variable
    // or a flag until a neighbour says otherwise.
    for typed in ["f", "d", "b", "z", "x y z"] {
        assert_eq!(solver.solve(typed, true), typed, "terminal: {typed}");
    }
    assert_eq!(solver.solve("f rfr", true), "а как");
    // A capital letter, a look-alike (c / с) and a letter glued to
    // punctuation are never decided alone.
    solver.kept_everywhere(&["F", "c", "C", "f.", "(f)", "f, g"]);
    // A clause boundary is where a Russian conjunction starts.
    assert_eq!(solver.solve("понятно, f как", false), "понятно, а как");
}

#[test]
fn short_reading_requires_matching_context_not_a_specific_key() {
    let mut solver = Solver::new();
    for (typed, expected) in [
        ("текст c nj,jq", "текст с тобой"),
        ("выбрал ne cnjhjye", "выбрал ту сторону"),
    ] {
        assert_eq!(solver.solve(typed, false), expected);
    }
    assert_eq!(solver.solve("выбрал ne cnjhjye", true), "выбрал ne сторону");
    solver.kept_everywhere(&["выбрал ne", "нажми c потом", "git checkout c", "press c"]);

    // A different keyboard can put a visibly different letter on the same key.
    solver.map.insert('c' as u16, 'я' as u16);
    assert_eq!(solver.solve("c", false), "я");
    assert_eq!(solver.solve("c", true), "c");
}

#[test]
fn audit_is_recognized_without_neighbours() {
    let solver = Solver::new();
    for strict in [false, true] {
        assert_eq!(solver.solve("felbn", strict), "аудит");
        assert_eq!(solver.solve("\"felbn\"", strict), "\"аудит\"");
        assert_eq!(solver.solve("audit", strict), "audit");
    }
}

#[test]
fn strict_mode_requires_context_for_two_letter_russian_words() {
    let solver = Solver::new();
    assert_eq!(solver.solve("yt", false), "не");
    assert_eq!(solver.solve("yt", true), "yt");
}

/// The frequency lists themselves are the regression suite.
#[test]
fn frequency_lists_round_trip() {
    let solver = Solver::new();
    for (file, minimum) in [("Resources/ru.txt", 0.985), ("Resources/en.txt", 0.97)] {
        let text = std::fs::read_to_string(file).unwrap();
        let (mut total, mut fixed, mut wrong, mut damaged) = (0, 0, 0, Vec::new());
        for word in text.split_whitespace().take(5000) {
            // Typed in the right layout: nothing may change, in any app,
            // with or without sentence punctuation.
            for strict in [false, true] {
                for suffix in ["", ".", ",", "?"] {
                    let line = format!("{word}{suffix}");
                    if word.chars().count() >= 3 && solver.solve(&line, strict) != line {
                        damaged.push(line);
                    }
                }
            }
            if word.chars().count() < 3 {
                continue;
            }
            let Some(typed) = solver.mistype(word) else {
                continue;
            };
            total += 1;
            let result = solver.solve(&typed, false);
            if result == word {
                fixed += 1;
            } else if result != typed {
                println!("wrong: {typed} -> {result} (expected {word})");
                wrong += 1;
            }
        }
        let share = fixed as f64 / total as f64;
        println!(
            "{file}: {fixed}/{total} restored ({:.1}%), {wrong} wrong, {} damaged",
            share * 100.0,
            damaged.len()
        );
        assert!(
            damaged.is_empty(),
            "{file}: valid words changed: {:?}",
            &damaged[..damaged.len().min(20)]
        );
        assert_eq!(wrong, 0, "{file}: restored to a different word");
        assert!(share >= minimum, "{file}: only {share:.3} restored");
    }
}
