mod common;

use common::{resources, t};
use macswitcher_core::engine::Rule;
use macswitcher_core::phrase::{
    CharMap, Dictionary, Glossary, InputStyle, append_recent, apply_changes, combine_changes, glossary_key,
    glossary_words, inverse_changes, layout_changes, match_glossary, plan_input, spelling_suggestion,
    valid_glossary_target,
};
use macswitcher_core::terminal::{TerminalEdit, can_retype_glossary_word};
use macswitcher_core::text::{Change, EditKind, NPOS, Text, upper_char};
use std::cell::RefCell;

fn glossary(pairs: &[(&str, &str)]) -> Glossary {
    pairs.iter().map(|(key, value)| (t(key), t(value))).collect()
}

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

fn layout_change(start: usize, from: &str, to: &str) -> Change {
    Change::new(start, t(from), t(to), EditKind::Layout)
}

#[test]
fn terminal_push_on_space() {
    let glossary = glossary(&[("пуш", "push")]);
    let input = t("пуш");
    let plan = plan_input(
        &input,
        Vec::new(),
        &glossary,
        &Default::default(),
        InputStyle::Literal,
        true,
    );
    let edits = combine_changes(plan.layout, &plan.terms);
    let corrected = apply_changes(&input, &edits);
    assert_eq!(corrected, t("push"));
    assert!(can_retype_glossary_word(&input, &input, &edits));
    assert!(!can_retype_glossary_word(&input, &t("ш"), &edits));

    let sentence = t("начинаем проверку пуш");
    let plan = plan_input(
        &sentence,
        Vec::new(),
        &glossary,
        &Default::default(),
        InputStyle::Literal,
        true,
    );
    let sentence_edits = combine_changes(plan.layout, &plan.terms);
    assert!(can_retype_glossary_word(&sentence, &t("пуш"), &sentence_edits));

    // The terminal receives the physical space before the deferred edit.
    let mut before = input;
    before.push(b' ' as u16);
    let mut after = corrected;
    after.push(b' ' as u16);
    let mut edit = TerminalEdit::new(before, after);
    let repeated = t("$ пуш\n$ пуш");
    assert!(!edit.locate(&repeated, NPOS));
    assert!(edit.locate(&repeated, repeated.len()));
    assert_eq!(edit.start(), t("$ пуш\n$ ").len());
    assert!(!edit.locate(&t("$ пуш\n$ другое"), t("$ пуш\n$ другое").len()));
    assert!(edit.locate(&t("$ пуш "), t("$ пуш ").len()));
    assert!(edit.locate(&t("$ пуш\u{a0}"), 6));
    assert!(edit.locate(&t("$ пуш "), 6));
    assert!(!edit.paste_visible(&t("$ пуш ")));
    assert!(edit.paste_visible(&t("$ push пуш ")));
    assert!(!edit.replacement_visible(&t("$ push пуш "), NPOS));
    assert!(!edit.replacement_visible(&t("$ push ш "), NPOS));
    assert!(!edit.replacement_visible(&t("$ push "), 2));
    assert!(edit.replacement_visible(&t("$ push "), 7));
    assert!(edit.replacement_visible(&t("$ push"), 6));
    assert!(edit.original_restored(&t("$ пуш "), 6));
    assert!(!edit.original_restored(&t("$ пуш push"), 6));

    let mut with_tail = TerminalEdit::new(t("пуш "), t("push "));
    assert!(with_tail.locate(&t("$ пуш хвост"), 6));
    assert!(!with_tail.replacement_visible(&t("$ push "), NPOS));
    assert!(with_tail.replacement_visible(&t("$ push хвост"), 7));
}

#[test]
fn live_input_uses_only_layout_and_explicit_replacements() {
    let rules = glossary(&[
        ("push", "пуш"),
        ("пуш в ветку", "git push origin"),
        ("пуш", "push"),
    ]);
    for (input, expected) in [
        ("PUSH", "пуш"),
        ("пуш", "пуш"),
        ("пуш в ветку", "git push origin"),
        ("echo a,b", "echo a,b"),
    ] {
        let input = t(input);
        let plan = plan_input(
            &input,
            Vec::new(),
            &rules,
            &Default::default(),
            InputStyle::Literal,
            true,
        );
        let edits = combine_changes(plan.layout, &plan.terms);
        assert_eq!(apply_changes(&input, &edits), t(expected));
    }
    assert_eq!(glossary_key(&t("Push")), t("push"));
    assert!(valid_glossary_target(&t("пуш")));

    let input = t("gei");
    let plan = plan_input(
        &input,
        vec![layout_change(0, "gei", "пуш")],
        &glossary(&[("пуш", "push")]),
        &Default::default(),
        InputStyle::Literal,
        true,
    );
    let edits = combine_changes(plan.layout, &plan.terms);
    assert_eq!(apply_changes(&input, &edits), t("push"));
    assert_eq!(apply_changes(&t("push"), &inverse_changes(&edits)), input);
}

#[test]
fn short_glossary_word_uses_both_neighbours() {
    let data = resources();
    let map = char_map();
    for entries in [Glossary::new(), glossary(&[("пуш", "push")])] {
        let personal = glossary_words(&entries);
        let target = if entries.is_empty() { "пуш" } else { "push" };
        for strict in [false, true] {
            for (typed, expected) in [
                ("сделать gei", format!("сделать {target}")),
                ("gei проекта", format!("{target} проекта")),
                ("git checkout gei", "git checkout gei".to_owned()),
                ("use gei", "use gei".to_owned()),
                ("use gei проекта", format!("use {target} проекта")),
                ("use gei today", "use gei today".to_owned()),
            ] {
                let line = t(typed);
                let layout = macswitcher_core::phrase::layout_changes_with_forms(
                    &line,
                    &map,
                    &data.words,
                    &data.tools,
                    &data.typos,
                    &|_, _| Rule::Unknown,
                    &personal,
                    &|_| false,
                    strict,
                );
                let plan = plan_input(&line, layout, &entries, &data.typos, InputStyle::Literal, true);
                let edits = combine_changes(plan.layout, &plan.terms);
                let result = apply_changes(&line, &edits);
                assert_eq!(
                    String::from_utf16_lossy(&result),
                    expected,
                    "{typed}, strict={strict}"
                );
                assert_eq!(apply_changes(&result, &inverse_changes(&edits)), line);
                if typed == "сделать gei" && !entries.is_empty() {
                    assert!(can_retype_glossary_word(&line, &t("gei"), &edits));
                }
            }
        }
    }
}

#[test]
fn live_input_handles_reported_russian_examples() {
    let data = resources();
    let glossary = glossary(&[("пуш", "push")]);
    let map = char_map();
    for (input, expected) in [
        ("ghj,tk", "пробел"),
        ("превет я дулал рабоат долее", "привет я думал работа долее"),
        (
            "пробел какая проблемма щас сделать пуш",
            "пробел какая проблема сейчас сделать push",
        ),
        ("echo a,b", "echo a,b"),
    ] {
        let input = t(input);
        let layout = layout_changes(
            &input,
            &map,
            &data.words,
            &data.tools,
            &data.typos,
            &|_, _| Rule::Unknown,
            &glossary_words(&glossary),
        );
        let plan = plan_input(&input, layout, &glossary, &data.typos, InputStyle::Literal, true);
        let edits = combine_changes(plan.layout, &plan.terms);
        assert_eq!(apply_changes(&input, &edits), t(expected));
    }
}

#[test]
fn live_input_resolves_f_on_the_next_russian_word_boundary() {
    let data = resources();
    let entries = Glossary::new();
    let personal = glossary_words(&entries);
    let map = char_map();
    let on_space = |line: &[u16], style| {
        let changes = layout_changes(
            line,
            &map,
            &data.words,
            &data.tools,
            &data.typos,
            &|_, _| Rule::Unknown,
            &personal,
        );
        let plan = plan_input(line, changes, &entries, &data.typos, style, true);
        combine_changes(plan.layout, &plan.terms)
    };

    let prose = InputStyle::Prose {
        preceding: &[],
        guess: &|_| Text::new(),
        lemma: &|_| None,
    };
    for style in [InputStyle::Literal, prose] {
        for next in ["как", "rfr"] {
            let mut line = Vec::new();
            for (typed, expected) in [
                // «а» outweighs a lone Latin f on the first space already.
                ("f", "а "),
                (next, "а как "),
                ("же", "а как же "),
                ("быть!", "а как же быть! "),
            ] {
                line.extend(t(typed));
                let edits = on_space(&line, style);
                let corrected = apply_changes(&line, &edits);
                assert_eq!(apply_changes(&corrected, &inverse_changes(&edits)), line);
                line = corrected;
                line.push(b' ' as u16);
                assert_eq!(String::from_utf16_lossy(&line), expected, "{typed}");
            }
        }
    }

    let clause = t("понятно, f как");
    let edits = on_space(&clause, InputStyle::Literal);
    assert_eq!(apply_changes(&clause, &edits), t("понятно, а как"));
    for kept in [
        "f file",
        "press f",
        "нажми f потом",
        "F как",
        "f. Как",
        "git add f файл",
        "find . -type f имя",
        "нажми `f` потом",
        "параметр -f как",
    ] {
        let line = t(kept);
        let edits = on_space(&line, InputStyle::Literal);
        assert_eq!(apply_changes(&line, &edits), line, "{kept}");
    }
}

#[test]
fn mixed_kit_sentence_at_live_word_boundaries() {
    use macswitcher_core::phrase::{InputBoundaries, layout_character};

    let data = resources();
    let map = char_map();
    let entries = glossary(&[("шаблон", "сделан kit и всё же")]);
    let personal = glossary_words(&entries);
    let guess = |w: &[u16]| spelling_suggestion(w, &data.words, &|_| None);
    let on_space = |line: &[u16], bounds: InputBoundaries, prose: bool| {
        let (prefix, part) = line.split_at(bounds.literal_end);
        let layout = layout_changes(
            part,
            &map,
            &data.words,
            &data.tools,
            &data.typos,
            &|_, _| Rule::Unknown,
            &personal,
        );
        let style = if prose {
            InputStyle::Prose {
                preceding: prefix,
                guess: &guess,
                lemma: &|_| None,
            }
        } else {
            InputStyle::Literal
        };
        let mut plan = plan_input(part, layout, &entries, &data.typos, style, true).in_recent_text(bounds);
        if prose {
            macswitcher_core::candidates::Candidates {
                map: &map,
                words: &data.words,
                tools: &data.tools,
                personal: &personal,
                known_form: &|_| false,
            }
            .complete(line, &mut plan, &guess);
        }
        combine_changes(plan.layout, &plan.terms)
    };

    for (prose, input, expected) in [
        (true, "cjukfcty!", "согласен!"),
        (true, "готово! теперь", "готово! теперь"),
        (true, "готово ! теперь", "готово! теперь"),
        (true, "готово ?! теперь", "готово?! теперь"),
        (true, "ghbdtn… vbh", "привет… мир"),
        (false, "готово ! теперь", "готово ! теперь"),
        (
            true,
            "xnj,s c nj,jq j,ofnmcz ujkjcjv",
            "чтобы с тобой общаться голосом",
        ),
        (true, "gecnm", "пусть"),
        (true, "текст c nj,jq", "текст с тобой"),
        (true, "выбрал ne cnjhjye", "выбрал ту сторону"),
        (true, "я выбрал ne ahfpe", "я выбрал ту фразу"),
        (true, "нажми x gjnjv", "нажми x потом"),
        (true, "нажми C gjnjv", "нажми C потом"),
        (true, "нажми (c) gjnjv", "нажми (c) потом"),
        (true, "нажми c! gjnjv", "нажми c! потом"),
        (true, "нажми `c` gjnjv", "нажми `c` потом"),
        (true, "нажми c потом", "нажми c потом"),
        (true, "git checkout c", "git checkout c"),
        (
            true,
            "сегодня нужно снова инфомраиця",
            "сегодня нужно снова информация",
        ),
        (
            true,
            "сегодня нужно снова byajvhfbwz",
            "сегодня нужно снова информация",
        ),
        (
            true,
            "please check this infomraiton",
            "please check this information",
        ),
        (true, "инфомраиця", "инфомраиця"),
        (
            true,
            "сегодня нужно снова /инфомраиця",
            "сегодня нужно снова /инфомраиця",
        ),
        (
            true,
            "класссс неееет блииин привееет",
            "класссс неееет блииин привееет",
        ),
        (
            true,
            "сегодня нужно снова jabutttnm",
            "сегодня нужно снова офигеееть",
        ),
        (true, "сегодня нужно снова jgffff", "сегодня нужно снова опаааа"),
        (
            true,
            "сегодня нужно снова ghjdhtbnm",
            "сегодня нужно снова проверить",
        ),
        (true, "please check this учфьзуд", "please check this example"),
        (true, "сегодня нужно снова ghbdn", "сегодня нужно снова привет"),
        (true, "please check this ghbdn", "please check this ghbdn"),
        (true, "сегодня нужно снова djjjjj!", "сегодня нужно снова вооооо!"),
        (
            true,
            "вооооо дааа урааа ну sooo coool!",
            "вооооо дааа урааа ну sooo coool!",
        ),
        (
            true,
            "сегодня нужно снова /ghbdn git",
            "сегодня нужно снова /ghbdn git",
        ),
        (false, "сегодня нужно снова ghbdn", "сегодня нужно снова ghbdn"),
        (
            true,
            "почему  я запускаю так worker@working ~/github % blackbox у меян открывается старый интерфейс а через target jnrhsdftnmcz новый",
            "почему я запускаю так worker@working ~/github % blackbox у меня открывается старый интерфейс, а через target открывается новый",
        ),
        (true, "можно греться и смотреться", "можно греться и смотреться"),
        (
            true,
            "bynthatc [hfvftn вертикальные полосы с разрывами",
            "интерфейс хромает вертикальные полосы с разрывами",
        ),
        (true, "интерфес храмает", "интерфейс хромает"),
        (
            true,
            "посмотри как сделан kit b dct;t что тоидет не так",
            "посмотри, как сделан kit, и всё же что-то идёт не так",
        ),
        (
            false,
            "посмотри как сделан kit b dct;t что тоидет не так",
            "посмотри как сделан kit и всё же что-то идёт не так",
        ),
        (
            true,
            "шаблон что тоидёт не так",
            "сделан kit и всё же что-то идёт не так",
        ),
        (
            true,
            "сделан kit и всё же работает",
            "сделан kit и всё же работает",
        ),
        (
            true,
            "сделан kit. И всё же что-то идёт не так",
            "сделан kit. И всё же что-то идёт не так",
        ),
    ] {
        let mut line = Vec::new();
        let mut bounds = InputBoundaries::default();
        for word in input.split(' ') {
            if word.is_empty() {
                line.push(b' ' as u16);
                continue;
            }
            line.extend(t(word));
            let edits = on_space(&line, bounds, prose);
            let corrected = apply_changes(&line, &edits);
            let inverse = inverse_changes(&edits);
            assert_eq!(apply_changes(&corrected, &inverse), line, "{word}");
            bounds = bounds.after_edits(&edits, false);
            if word == "dct;t" {
                assert!(corrected.ends_with(&t("kit и всё же")));
                assert_eq!(layout_character(&edits), Some('в' as u16));
            }
            if word == "тоидет" {
                let mut undone = line.clone();
                undone.extend(t(" не"));
                let undo_bounds = bounds.after_edits(&inverse, true);
                assert!(on_space(&undone, undo_bounds, prose).is_empty());
            }
            line = corrected;
            line.push(b' ' as u16);
        }
        line.pop();
        assert_eq!(String::from_utf16_lossy(&line), expected, "{input}");
    }
}

#[test]
fn learned_language_only_supplements_short_context() {
    use macswitcher_core::candidates::{Candidates, LanguageProfile};
    let data = resources();
    let candidates = Candidates {
        map: &char_map(),
        words: &data.words,
        tools: &data.tools,
        personal: &Dictionary::new(),
        known_form: &|_| false,
    };
    let mut profile = LanguageProfile::default();
    for _ in 0..24 {
        profile.observe(&t("сегодня"), &data.words, &data.tools);
    }
    let saved = profile.balance();
    for ignored in ["git status", "~/github", "worker@working", "вооооо", "git"] {
        profile.observe(&t(ignored), &data.words, &data.tools);
    }
    assert_eq!(saved, profile.balance());
    let solve = |text: &str, profile| {
        let line = t(text);
        let mut plan = plan_input(
            &line,
            vec![],
            &Glossary::new(),
            &data.typos,
            InputStyle::Literal,
            true,
        );
        candidates.complete_with_profile(
            &line,
            &mut plan,
            &|w| spelling_suggestion(w, &data.words, &|_| None),
            profile,
        );
        String::from_utf16_lossy(&apply_changes(&line, &plan.terms.edits))
    };
    let restored = LanguageProfile::restore(saved);
    assert_eq!(solve("сегодня нужно ghbdn", &restored), "сегодня нужно привет");
    assert_eq!(
        solve("please check this учфьзуд", &restored),
        "please check this example"
    );
    assert_eq!(solve("ghbdn", &restored), "ghbdn");
    assert_eq!(
        solve("сегодня нужно ghbdn", &LanguageProfile::default()),
        "сегодня нужно ghbdn"
    );
}

#[test]
fn spelling_respects_commands_and_personal_rules() {
    let data = resources();
    let personal = glossary(&[("програма", "App")]);
    let guess = |w: &[u16]| spelling_suggestion(w, &data.words, &|_| None);
    for (typed, expected) in [
        ("git commmit", "git commmit"),
        ("програма не работатет", "App не работает"),
        ("привт /привт --привт", "привет /привт --привт"),
        ("exmple.com https://exmple.com", "exmple.com https://exmple.com"),
    ] {
        let input = t(typed);
        let plan = plan_input(
            &input,
            vec![],
            &personal,
            &data.typos,
            InputStyle::Spelling(&guess),
            true,
        );
        let edits = combine_changes(plan.layout, &plan.terms);
        let result = apply_changes(&input, &edits);
        assert_eq!(String::from_utf16_lossy(&result), expected);
        assert_eq!(apply_changes(&result, &inverse_changes(&edits)), input);
    }
}

#[test]
fn live_spelling_accepts_only_a_unique_russian_transposition() {
    let words = resources().words;
    let guess = |word: &[u16]| spelling_suggestion(word, &words, &|_| None);
    let input = t("Порблема, работа /порблема --порблема");
    let glossary = Glossary::new();
    let plan = plan_input(
        &input,
        Vec::new(),
        &glossary,
        &Default::default(),
        InputStyle::Prose {
            preceding: &[],
            guess: &guess,
            lemma: &|_| None,
        },
        true,
    );
    assert_eq!(
        apply_changes(&input, &combine_changes(plan.layout, &plan.terms)),
        t("Проблема, работа /порблема --порблема")
    );
    let ambiguous = Dictionary::from([t("гбаед"), t("багед")]);
    assert!(spelling_suggestion(&t("бгаед"), &ambiguous, &|_| None).is_empty());
}

#[test]
fn phrase_checks() {
    let data = resources();
    let words = &data.words;
    let tools = &data.tools;
    let typos = &data.typos;
    let map = char_map();
    let empty_words = Dictionary::new();

    type Policy = Box<dyn Fn(&[u16], &[u16]) -> Rule>;
    let rule: RefCell<Policy> = RefCell::new(Box::new(|_: &[u16], _: &[u16]| Rule::Unknown));

    let fix = |input: &str| -> Text {
        let text = t(input);
        let policy = rule.borrow();
        apply_changes(
            &text,
            &layout_changes(&text, &map, words, tools, typos, &**policy, &empty_words),
        )
    };

    assert!(!words.contains(&t("микропрограммный")));
    assert_eq!(fix("новый vbrhjghjuhfvvysq код"), t("новый микропрограммный код"));
    assert_eq!(fix("vbrhjghjuhfvvysq"), t("vbrhjghjuhfvvysq"));
    assert_eq!(
        fix("git --vbrhjghjuhfvvysq /vbrhjghjuhfvvysq"),
        t("git --vbrhjghjuhfvvysq /vbrhjghjuhfvvysq")
    );
    let extended = {
        let policy = rule.borrow();
        layout_changes(
            &t("новый vbrhjghjuhfvvysq"),
            &map,
            words,
            tools,
            typos,
            &**policy,
            &empty_words,
        )
    };
    assert_eq!(extended.len(), 1);
    assert_eq!(extended[0].from, t("vbrhjghjuhfvvysq"));
    assert_eq!(extended[0].to, t("микропрограммный"));
    // The native tap replays a standalone word only when from == ruleFrom.
    // Keep contextual edits on the path that already accepted the decision.
    assert_eq!(extended[0].rule_from, t("новый vbrhjghjuhfvvysq"));
    assert_eq!(extended[0].rule_to, t("новый микропрограммный"));

    *rule.borrow_mut() = Box::new(|from: &[u16], _: &[u16]| {
        if from == t("новый vbrhjghjuhfvvysq") {
            Rule::Keep
        } else {
            Rule::Unknown
        }
    });
    assert_eq!(fix("новый vbrhjghjuhfvvysq"), t("новый vbrhjghjuhfvvysq"));
    *rule.borrow_mut() = Box::new(|_: &[u16], _: &[u16]| Rule::Unknown);

    assert_eq!(fix("гш"), t("UI"));
    assert_eq!(fix("гш гч йф ьд"), t("UI UX QA ML"));
    assert_eq!(fix("проверил гш!"), t("проверил UI!"));
    assert_eq!(fix("ГШ сшк на го гк ui"), t("ГШ сшк на го гк ui"));
    assert_eq!(fix("git --гш /гш `гш` гш_1"), t("git --гш /гш `гш` гш_1"));
    *rule.borrow_mut() = Box::new(|from: &[u16], _: &[u16]| {
        if from == t("гш") {
            Rule::Keep
        } else {
            Rule::Unknown
        }
    });
    assert_eq!(fix("гш гч"), t("гш UX"));
    *rule.borrow_mut() = Box::new(|_: &[u16], _: &[u16]| Rule::Unknown);

    assert_eq!(fix("gjxtve z"), t("почему я"));
    assert_eq!(fix("почему z"), t("почему я"));
    assert_eq!(fix("почему b"), t("почему и"));
    assert_eq!(fix("git checkout -b z"), t("git checkout -b z"));
    // «я» and «и» are far more common than a lone z or b.
    assert_eq!(fix("z b"), t("я и"));
    assert_eq!(fix("git b"), t("git b"));
    assert_eq!(fix("почему Z"), t("почему Z"));
    assert_eq!(fix("почему `b`"), t("почему `b`"));
    assert_eq!(fix("d tmux"), t("в tmux"));
    assert_eq!(fix("d"), t("в"));
    assert_eq!(fix("git -d tmux"), t("git -d tmux"));
    assert_eq!(fix("`d tmux`"), t("`d tmux`"));
    assert_eq!(fix("d tmuxinator"), t("в tmuxinator"));
    assert_eq!(
        fix("gj cvscke иногд надо перепроверять несколько слов"),
        t("по смыслу иногд надо перепроверять несколько слов")
    );
    assert_eq!(fix("deepseek yt hfcgjpyfkjv"), t("deepseek не распозналом"));
    assert_eq!(fix("вуузыуул"), t("deepseek"));
    assert_eq!(fix("вуузыуул yt hfcgjpyfkjv"), t("deepseek не распозналом"));
    assert_eq!(
        fix("git checkout -b branch_name"),
        t("git checkout -b branch_name")
    );

    let report = t("продолжаем с настройкаим перевод на новый kit pfrkflrf tx watch");
    let _ = report;

    let mut terminal = TerminalEdit::new(t("деплой "), t("deploy "));
    assert!(terminal.locate(&t("$ деплой "), 9) && terminal.start() == 2);
    assert!(!terminal.paste_visible(&t("$ деплой ")));
    assert!(!terminal.paste_visible(&t("$ деплой deploy ")));
    assert!(!terminal.paste_visible(&t("$ deploдеплой ")));
    assert!(!terminal.paste_visible(&t("X deploy деплой ")));
    assert!(terminal.paste_visible(&t("$ deploy деплой ")));
    assert!(terminal.paste_visible(&t("$ deploy деплой\n")));
    assert!(!terminal.paste_visible(&t("$ deploy деплойXYZ")));
    assert!(terminal.probe_visible(&t("$ deploy деплой 1хвост"), '1' as u16));
    assert!(!terminal.probe_visible(&t("$ deploy 1деплой хвост"), '1' as u16));

    let mut manual = TerminalEdit::new(t("комит"), t("git commit"));
    assert!(manual.locate(&t("> комит"), NPOS));
    assert!(manual.paste_visible(&t("> git commitкомит")));
    let mut undo = TerminalEdit::new(t("deploy "), t("деплой "));
    assert!(undo.locate(&t("cmd deploy "), NPOS));
    assert!(undo.paste_visible(&t("cmd деплой deploy ")));
    assert!(!manual.locate(&t("history комит\n> комит"), NPOS));
    assert!(manual.locate(&t("history комит\n> комит"), 21));
    assert!(!manual.locate(&t("another pane"), NPOS));

    // Two visible copies are ambiguous without a caret.
    let mut agent = TerminalEdit::new(t("gkj[j ns "), t("плохо ты "));
    let current = t("history gkj[j ns\n  › метрики выглядят gkj[j ns \nfooter");
    assert!(!agent.locate(&current, NPOS));
    let mut deployment = TerminalEdit::new(t("деплой "), t("deploy "));
    let repeated = t("› деплой\nготово\n  › деплой\nfooter");
    assert!(!deployment.locate(&repeated, NPOS));

    let dictionary = glossary(&[
        ("пуш", "push"),
        ("комит", "commit"),
        ("коммит", "commit"),
        ("деплой", "deploy"),
        ("сделать коммит", "git commit"),
        ("пуш в ветку", "git push origin"),
        ("открыть пул реквест сейчас", "gh pr view --web"),
        ("ветка", "X"),
        ("си-ай", "CI"),
    ]);
    let expand = |input: &str, typing: bool| -> Text {
        let text = t(input);
        apply_changes(&text, &match_glossary(&text, &dictionary, typing).edits)
    };
    assert_eq!(glossary_key(&t(" Сделать  КОММИТ ")), t("сделать коммит"));
    assert_eq!(glossary_key(&t("си-ай")), t("си-ай"));
    assert_eq!(glossary_key(&t("ci ветка 2")), t("ci ветка 2"));
    for invalid in ["", "--пуш", "/пуш", "пуш\nкомит", "ветка=х"] {
        assert!(glossary_key(&t(invalid)).is_empty());
    }
    assert!(valid_glossary_target(&t("git commit -m \"Test\"")));
    for invalid in ["", " git", "git\ncommit", "git\tcommit"] {
        assert!(!valid_glossary_target(&t(invalid)));
    }
    assert_eq!(
        expand("ПУШ комит коммит деплой! (СИ-АЙ)", false),
        t("push commit commit deploy! (CI)")
    );
    assert_eq!(
        expand("готово, «сделать  КОММИТ» и открыть пул реквест сейчас.", false),
        t("готово, «git commit» и gh pr view --web.")
    );
    assert_eq!(
        expand("пушка антипуш пуш_1 /пуш --комит x=деплой `пуш комит`", false),
        t("пушка антипуш пуш_1 /пуш --комит x=деплой `пуш комит`")
    );
    assert_eq!(expand("сделать, коммит", false), t("сделать, commit"));
    assert_eq!(expand("пуш", true), t("пуш"));
    assert_eq!(expand("пуш в", true), t("пуш в"));
    assert_eq!(expand("пуш в ветку", true), t("git push origin"));
    assert_eq!(expand("пуш", false), t("push"));
    assert_eq!(expand("пуш!", true), t("push!"));
    assert_eq!(expand("пуш в чат", true), t("push в чат"));

    let pending = match_glossary(&t("ветка пуш в"), &dictionary, true);
    let combined = combine_changes(
        vec![layout_change(0, "ветка", "other"), layout_change(10, "в", "d")],
        &pending,
    );
    assert_eq!(pending.pending, 6);
    assert_eq!(apply_changes(&t("ветка пуш в"), &combined), t("X пуш в"));

    let phrase = t("Ветка, КОМИТ и ПУШ в ветку!");
    let edits = match_glossary(&phrase, &dictionary, false).edits;
    let replaced = apply_changes(&phrase, &edits);
    assert_eq!(replaced, t("X, commit и git push origin!"));
    let mut with_space = replaced.clone();
    with_space.push(' ' as u16);
    let mut original_with_space = phrase.clone();
    original_with_space.push(' ' as u16);
    assert_eq!(
        apply_changes(&with_space, &inverse_changes(&edits)),
        original_with_space
    );

    *rule.borrow_mut() = Box::new(|from: &[u16], _: &[u16]| {
        if from == t("d tmux") {
            Rule::Keep
        } else {
            Rule::Unknown
        }
    });
    assert_eq!(fix("d tmux"), t("d tmux"));
    assert_eq!(fix("d docker"), t("в docker"));
    *rule.borrow_mut() = Box::new(|_: &[u16], _: &[u16]| Rule::Unknown);

    let mut line = Text::new();
    for _ in 0..520 {
        append_recent(&mut line, 'x' as u16);
    }
    assert!(line.len() <= 256);
    append_recent(&mut line, ' ' as u16);
    append_recent(&mut line, 'd' as u16);
    assert_eq!(line, t("d"));
}

#[test]
fn bilingual_prose_composes_with_layout_glossary_and_undo() {
    let data = resources();
    let map = char_map();
    let dictionary = glossary(&[
        ("пуш", "push"),
        ("личная замена", "hello,world"),
        ("слово длинное", "термин"),
    ]);
    let personal = glossary_words(&dictionary);
    let known_lemma = |s: &[u16]| (s == t("думаю")).then(|| t("думать"));
    let guess = |w: &[u16]| spelling_suggestion(w, &data.words, &known_lemma);
    for (prior, input, expected) in [
        ("", "Превет,мир !", "Привет, мир!"),
        ("привет", " ,мир", ", мир"),
        ("", "я думаю что он здесь", "я думаю, что он здесь"),
        ("я думаю", " что он здесь", ", что он здесь"),
        ("", "я думаю, что он здесь", "я думаю, что он здесь"),
        ("", "I think that he knows", "I think that he knows"),
        ("", "я думаю что-то", "я думаю что-то"),
        ("", "gfhjkb", "пароли"),
        ("", "gfhjkm", "пароль"),
        (
            "",
            "gfhjkb gfhjkm vjq gfhjkm xnj jgznm yt nfr? yt vtyztn hfcrkflre djj,ot",
            "пароли пароль мой пароль что опять не так? не меняет раскладку вообще",
        ),
        (
            "",
            "посмотри как сделан kit b dct;t что тоидет не так",
            "посмотри, как сделан kit, и всё же что-то идёт не так",
        ),
        (
            "",
            "Посмотрите как устроена программа",
            "Посмотрите, как устроена программа",
        ),
        ("", "он устал и всё же работает", "он устал и всё же работает"),
        ("", "посмотри как обычно", "посмотри как обычно"),
        (
            "",
            "`посмотри как сделан kit b dct;t что тоидет`",
            "`посмотри как сделан kit b dct;t что тоидет`",
        ),
        ("", "личная замена", "hello,world"),
        ("", "превет,пуш", "привет, push"),
        ("", "ghj,tk", "пробел"),
        ("", "ghtdtn ,мир", "привет, мир"),
        ("", "hello,   wrold", "hello, world"),
        (
            "",
            "git --flag,word src/foo,bar foo.bar,baz x=y,z a,b",
            "git --flag,word src/foo,bar foo.bar,baz x=y,z a,b",
        ),
        (
            "",
            "1.25 https://host/a,b name@example.org `hello,wrold`",
            "1.25 https://host/a,b name@example.org `hello,wrold`",
        ),
        ("", "пуш,слово", "push, слово"),
        ("", "🙂 привет,мир", "🙂 привет, мир"),
    ] {
        let line = t(input);
        let layout = layout_changes(
            &line,
            &map,
            &data.words,
            &data.tools,
            &data.typos,
            &|_, _| Rule::Unknown,
            &personal,
        );
        let plan = plan_input(
            &line,
            layout,
            &dictionary,
            &data.typos,
            InputStyle::Prose {
                preceding: &t(prior),
                guess: &guess,
                lemma: &known_lemma,
            },
            true,
        );
        let edits = combine_changes(plan.layout, &plan.terms);
        for edit in &edits {
            assert_eq!(line[edit.start..edit.end()], edit.from, "{input}");
        }
        let result = apply_changes(&line, &edits);
        if input == "gfhjkb" || input == "gfhjkm" {
            assert_eq!(
                macswitcher_core::phrase::layout_character(&edits),
                Some('п' as u16)
            );
        }
        if input == "ghtdtn ,мир" {
            assert_eq!(
                macswitcher_core::phrase::layout_character(&edits),
                Some('п' as u16)
            );
        }
        assert_eq!(String::from_utf16_lossy(&result), expected, "{input}");
        assert_eq!(apply_changes(&result, &inverse_changes(&edits)), line, "{input}");
    }
    for source in ["echo hello,world", "я думаю что он", "repositoreis"] {
        let line = t(source);
        let plan = plan_input(
            &line,
            Vec::new(),
            &dictionary,
            &data.typos,
            InputStyle::Literal,
            true,
        );
        assert!(plan.terms.edits.is_empty(), "{source}");
    }
}

// On the Russian layout the keys . , ; ' " : are the letters ю б ж э Э Ж.
// A wrong-layout word keeps them: `ltkf.` is «делаю», never «дела.».
#[test]
fn punctuation_keys_that_are_russian_letters_stay_in_the_word() {
    let data = resources();
    let map = char_map();
    let personal = Dictionary::new();
    let fix = |typed: &str| {
        let line = t(typed);
        let changes = layout_changes(
            &line,
            &map,
            &data.words,
            &data.tools,
            &data.typos,
            &|_, _| Rule::Unknown,
            &personal,
        );
        String::from_utf16_lossy(&apply_changes(&line, &changes))
    };
    for (typed, expected) in [
        ("ltkf.", "делаю"),
        ("ctvm.", "семью"),
        ("xfcnm.", "частью"),
        ("z pyf.", "я знаю"),
        ("z levf.", "я думаю"),
        ("z k.,k.", "я люблю"),
        ("xnj,s c nj,jq j,ofnmcz ujkjcjv", "чтобы с тобой общаться голосом"),
        ("'nf;", "этаж"),
        ("ghbdtn", "привет"),
        ("ghbdtn rfr ltkf", "привет как дела"),
        // A known English word keeps its sentence punctuation.
        ("at.", "at."),
        ("ok.", "ok."),
        ("hello, world.", "hello, world."),
        ("привет.", "привет."),
        ("руддщю", "hello."),
        ("руддщб цщкдвю", "hello, world."),
        ("делаю", "делаю"),
        ("dc`", "всё"),
        ("to` hfp", "ещё раз"),
        ("ghbi`k", "пришёл"),
        ("`ls` rfr", "`ls` как"),
        ("(`ghbdtn`)", "(`ghbdtn`)"),
        ("`git", "`git"),
        ("этаж", "этаж"),
    ] {
        assert_eq!(fix(typed), expected, "{typed}");
    }
}
