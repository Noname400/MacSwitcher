mod common;

use common::{resources, t};
use macswitcher_core::engine::Rule;
use macswitcher_core::phrase::{
    CharMap, Dictionary, Glossary, PhrasePlan, apply_changes, check_grammar_runs,
    combine_changes, detect_topic, glossary_key, glossary_words, inverse_changes,
    known_corrections, layout_changes, learn_corrections, match_glossary, pending_rule_start,
    InputStyle, plan_input, plan_phrase, spelling_suggestion, preserves_numbers, proof_with_glossary, proofread, rule_prefixes, valid_glossary_target,
    valid_rule_source, valid_topic_marker, append_recent, agent_prompt_allows,
};
use macswitcher_core::terminal::{TerminalEdit, can_retype_glossary_word};
use macswitcher_core::text::{Change, EditKind, NPOS, Text, upper_char};
use std::cell::RefCell;

fn glossary(pairs: &[(&str, &str)]) -> Glossary {
    pairs
        .iter()
        .map(|(key, value)| (t(key), t(value)))
        .collect()
}

fn char_map() -> CharMap {
    let en = t("qwertyuiop[]asdfghjkl;'zxcvbnm,.");
    let ru = t("йцукенгшщзхъфывапролджэячсмитьбю");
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
    let plan = plan_input(&input, Vec::new(), &glossary, &Default::default(), InputStyle::Literal, true);
    let edits = combine_changes(plan.layout, &plan.terms);
    let corrected = apply_changes(&input, &edits);
    assert_eq!(corrected, t("push"));
    assert!(can_retype_glossary_word(&input, &input, &edits));
    assert!(!can_retype_glossary_word(&input, &t("ш"), &edits));

    let sentence = t("начинаем проверку пуш");
    let plan = plan_input(&sentence, Vec::new(), &glossary, &Default::default(), InputStyle::Literal, true);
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
    let rules = glossary(&[("push", "пуш"), ("пуш в ветку", "git push origin"), ("пуш", "push")]);
    for (input, expected) in [
        ("PUSH", "пуш"),
        ("пуш", "пуш"),
        ("пуш в ветку", "git push origin"),
        ("echo a,b", "echo a,b"),
    ] {
        let input = t(input);
        let plan = plan_input(&input, Vec::new(), &rules, &Default::default(), InputStyle::Literal, true);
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
fn live_input_handles_reported_russian_examples() {
    let data = resources();
    let glossary = glossary(&[("пуш", "push")]);
    let map = char_map();
    for (input, expected) in [
        ("ghj,tk", "пробел"),
        ("превет я дулал рабоат долее", "привет я думал работа долее"),
        ("пробел какая проблемма щас сделать пуш", "пробел какая проблема сейчас сделать push"),
        ("echo a,b", "echo a,b"),
    ] {
        let input = t(input);
        let layout = layout_changes(
            &input, &map, &data.words, &data.tools, &data.typos, &|_, _| Rule::Unknown,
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
                ("f", "f "),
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
        "f", "f file", "press f", "нажми f потом", "F как", "f. Как", "git add f файл",
        "find . -type f имя", "нажми `f` потом", "параметр -f как", "f я",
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
            part, &map, &data.words, &data.tools, &data.typos, &|_, _| Rule::Unknown, &personal,
        );
        let style = if prose {
            InputStyle::Prose { preceding: prefix, guess: &guess, lemma: &|_| None }
        } else {
            InputStyle::Literal
        };
        let plan = plan_input(part, layout, &entries, &data.typos, style, true).in_recent_text(bounds);
        combine_changes(plan.layout, &plan.terms)
    };

    for (prose, input, expected) in [
        (true, "посмотри как сделан kit b dct;t что тоидет не так",
         "посмотри, как сделан kit, и всё же что-то идёт не так"),
        (false, "посмотри как сделан kit b dct;t что тоидет не так",
         "посмотри как сделан kit и всё же что-то идёт не так"),
        (true, "шаблон что тоидёт не так", "сделан kit и всё же что-то идёт не так"),
        (true, "сделан kit и всё же работает", "сделан kit и всё же работает"),
        (true, "сделан kit. И всё же что-то идёт не так", "сделан kit. И всё же что-то идёт не так"),
    ] {
        let mut line = Vec::new();
        let mut bounds = InputBoundaries::default();
        for word in input.split_whitespace() {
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
fn live_spelling_accepts_only_a_unique_russian_transposition() {
    let words = resources().words;
    let guess = |word: &[u16]| spelling_suggestion(word, &words, &|_| None);
    let input = t("Порблема, работа /порблема --порблема");
    let glossary = Glossary::new();
    let plan = plan_input(&input, Vec::new(), &glossary, &Default::default(), InputStyle::Prose { preceding: &[], guess: &guess, lemma: &|_| None }, true);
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
    let no_guess = |_: &[u16]| Text::new();
    let empty_words = Dictionary::new();

    let rule: RefCell<Box<dyn Fn(&[u16], &[u16]) -> Rule>> =
        RefCell::new(Box::new(|_: &[u16], _: &[u16]| Rule::Unknown));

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
    assert_eq!(fix("z b"), t("z b"));
    assert_eq!(fix("git b"), t("git b"));
    assert_eq!(fix("почему Z"), t("почему Z"));
    assert_eq!(fix("почему `b`"), t("почему `b`"));
    assert_eq!(fix("d tmux"), t("в tmux"));
    assert_eq!(fix("d"), t("d"));
    assert_eq!(fix("git -d tmux"), t("git -d tmux"));
    assert_eq!(fix("`d tmux`"), t("`d tmux`"));
    assert_eq!(fix("d tmuxinator"), t("d tmuxinator"));
    assert_eq!(
        fix("gj cvscke иногд надо перепроверять несколько слов"),
        t("по смыслу иногд надо перепроверять несколько слов")
    );
    assert_eq!(fix("deepseek yt hfcgjpyfkjv"), t("deepseek не распозналом"));
    assert_eq!(fix("вуузыуул"), t("deepseek"));
    assert_eq!(fix("вуузыуул yt hfcgjpyfkjv"), t("deepseek не распозналом"));
    assert_eq!(fix("git checkout -b branch_name"), t("git checkout -b branch_name"));

    let report = t("продолжаем с настройкаим перевод на новый kit pfrkflrf tx watch");
    assert_eq!(
        proofread(&fix("продолжаем с настройкаим перевод на новый kit pfrkflrf tx watch"), typos, &no_guess, &empty_words),
        t("продолжаем с настройками перевод на новый kit закладка tx watch")
    );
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

    let mut agent = TerminalEdit::new(t("gkj[j ns "), t("плохо ты "));
    let leading = t("метрики выглядят ");
    let current = t("history gkj[j ns\n  › метрики выглядят gkj[j ns \nfooter");
    assert!(!agent.locate(&current, NPOS));
    assert!(agent.locate_agent_prompt(&current, &leading, NPOS));
    let found = current.windows(t("gkj[j ns").len()).rposition(|w| w == t("gkj[j ns")).unwrap();
    assert_eq!(agent.start(), found);
    assert!(agent.locate_agent_prompt(&current, &leading, agent.start() + t("gkj[j ns ").len()));
    assert!(!agent.locate_agent_prompt(&current, &leading, agent.start()));
    assert!(!agent.locate_agent_prompt(&current, &[], NPOS));
    let old_prompt = {
        let mut text = current.clone();
        text.extend(t("\n  › другой ввод"));
        text
    };
    assert!(!agent.locate_agent_prompt(&old_prompt, &leading, NPOS));
    assert!(!agent.locate_agent_prompt(&t("$ метрики выглядят gkj[j ns "), &leading, NPOS));
    assert!(!agent.locate_agent_prompt(&t("› метрики выглядят gkj[j ns хвост"), &leading, NPOS));
    let mut deployment = TerminalEdit::new(t("деплой "), t("deploy "));
    let repeated = t("› деплой\nготово\n  › деплой\nfooter");
    assert!(!deployment.locate(&repeated, NPOS));
    assert!(deployment.locate_agent_prompt(&repeated, &[], NPOS));
    let found = repeated.windows(t("деплой").len()).rposition(|w| w == t("деплой")).unwrap();
    assert_eq!(deployment.start(), found);
    assert!(deployment.locate_agent_prompt(&repeated, &[], deployment.start() + t("деплой").len()));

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
    assert_eq!(expand("ПУШ комит коммит деплой! (СИ-АЙ)", false), t("push commit commit deploy! (CI)"));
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
    assert_eq!(apply_changes(&with_space, &inverse_changes(&edits)), original_with_space);

    let personal = glossary(&[("дипсик", "deepseek")]);
    let plan = |line: &str, entries: &Glossary, typing: bool| -> PhrasePlan {
        let text = t(line);
        let policy = rule.borrow();
        plan_phrase(
            &text,
            layout_changes(
                &text,
                &map,
                words,
                tools,
                typos,
                &**policy,
                &glossary_words(entries),
            ),
            entries,
            typos,
            NPOS,
            typing,
        )
    };
    let check_plan = |line: &str, entries: &Glossary, wanted: &str, typing: bool| {
        let text = t(line);
        let planned = plan(line, entries, typing);
        let changes = combine_changes(planned.layout.clone(), &planned.terms);
        assert_eq!(apply_changes(&text, &changes), t(wanted), "line: {line}");
        assert_eq!(
            apply_changes(&t(wanted), &inverse_changes(&changes)),
            text,
            "inverse line: {line}"
        );
        if !typing {
            let decoded = apply_changes(&text, &planned.layout);
            let terms = match_glossary(&decoded, entries, false);
            let proved = proof_with_glossary(&decoded, &terms, |part| {
                proofread(part, typos, &no_guess, &Dictionary::new())
            });
            assert_eq!(proved, t(wanted), "proof line: {line}");
        }
    };

    let agent_input = t("vtnhbrb dsukzlzn gkj[j ns njxyj bcgjkmpjdfk kit?");
    let agent_output = t("метрики выглядят плохо ты точно использовал kit?");
    check_plan(
        "vtnhbrb dsukzlzn gkj[j ns njxyj bcgjkmpjdfk kit?",
        &dictionary,
        "метрики выглядят плохо ты точно использовал kit?",
        false,
    );

    let edits_for_space = |line: &str| -> Vec<Change> {
        let planned = plan(line, &dictionary, true);
        combine_changes(planned.layout, &planned.terms)
    };
    let mut actual = Text::new();
    for c in agent_input.clone() {
        if c == ' ' as u16 {
            let edits = edits_for_space(&String::from_utf16(&actual).unwrap());
            if agent_prompt_allows(&actual, 0, &edits) {
                actual = apply_changes(&actual, &edits);
            }
        }
        actual.push(c);
    }
    assert_eq!(actual, agent_output);

    let standalone = t("vtnhbrb");
    let command_args = t("echo vtnhbrb dsukzlzn");
    assert!(!agent_prompt_allows(&standalone, 0, &edits_for_space("vtnhbrb")));
    assert!(!agent_prompt_allows(&command_args, 0, &edits_for_space("echo vtnhbrb dsukzlzn")));

    for (input, output) in [
        ("деплой", "deploy"),
        ("ltgkjq", "deploy"),
        ("kit деплой", "kit deploy"),
        ("gthtrk.xtybt", "переключение"),
        ("gthtrk.xtybt chf,fnsdftn редко !", "переключение срабатывает редко!"),
        ("почему z", "почему я"),
        ("гш", "UI"),
    ] {
        let edits = edits_for_space(input);
        assert!(
            agent_prompt_allows(&t(input), 0, &edits),
            "agent prompt rejects {input}"
        );
        assert_eq!(apply_changes(&t(input), &edits), t(output));
    }
    let after_deploy = t("deploy chf,fnsdftn");
    assert!(agent_prompt_allows(&after_deploy, 7, &edits_for_space("deploy chf,fnsdftn")));
    assert!(!agent_prompt_allows(&t("пуш"), 0, &edits_for_space("пуш")));

    for typing in [false, true] {
        check_plan("новый vbrhjghjuhfvvysq", &dictionary, "новый микропрограммный", typing);
        check_plan("🙂 xnj yt hf,jnftn !", &dictionary, "🙂 что не работает!", typing);
        check_plan("xnj ybxtuj yt hf,jnftn", &dictionary, "что ничего не работает", typing);
        check_plan(
            "z lj,fdbk rk.x deepseek yj ytgjqve cj[hfybkcz jy bkb",
            &dictionary,
            "я добавил ключ DeepSeek но не пойму сохранился он или",
            typing,
        );
        check_plan("xnj yt nftr c nj,jq !", &dictionary, "что не так с тобой!", typing);
        check_plan(
            "z lj,fdbk rk.x deepseek yj ytgjqve cj[hfybkcz jy bkb что xnj yt nftr c nj,jq !",
            &dictionary,
            "я добавил ключ DeepSeek но не пойму сохранился он или что что не так с тобой!",
            typing,
        );
        check_plan("привет,здесь", &dictionary, "привет, здесь", typing);
        check_plan("гш", &dictionary, "UI", typing);
        check_plan("проверил гш ", &dictionary, "проверил UI ", typing);
        check_plan("гш", &glossary(&[("гш", "general staff")]), "general staff", typing);
        check_plan("clj[kf vfnthbycrfz плата !", &dictionary, "сдохла материнская плата!", typing);
        check_plan("сдохла vfnthbycrfz", &dictionary, "сдохла материнская", typing);
        check_plan("сдохла материнская плата !", &dictionary, "сдохла материнская плата!", typing);
        check_plan("gjxtve z", &dictionary, "почему я", typing);
        check_plan("ltgkjq", &dictionary, "deploy", typing);
        check_plan("ltgkjq b", &dictionary, "deploy и", typing);
        check_plan("деплой b", &dictionary, "deploy и", typing);
        check_plan("gjxtve z ltgkjq b ", &dictionary, "почему я deploy и ", typing);
        check_plan(
            "git checkout -b z /ltgkjq `ltgkjq b`",
            &dictionary,
            "git checkout -b z /ltgkjq `ltgkjq b`",
            typing,
        );
    }
    check_plan("ltgkjq b", &glossary(&[]), "деплой и", false);
    check_plan("ltgkjq b", &glossary(&[("деплой", "ship now")]), "ship now и", false);
    check_plan("lbgcbr b", &personal, "deepseek и", false);
    check_plan(
        "lbgcbr kjrfkmyj",
        &glossary(&[("дипсик локально", "ollama run")]),
        "ollama run",
        false,
    );
    check_plan("ltgkjq b", &glossary(&[("деплой и", "ship")]), "ship", false);

    let longer = glossary(&[("деплой", "ship"), ("деплой сразу", "ship now")]);
    check_plan("ltgkjq", &longer, "ltgkjq", true);
    assert_eq!(plan("ltgkjq", &longer, true).terms.pending, 0);
    check_plan("ltgkjq сразу", &longer, "ship now", true);

    let alias = plan("ltgkjq", &dictionary, false).terms.edits[0].clone();
    assert_eq!(alias.from, t("ltgkjq"));
    assert_eq!(alias.rule_to, t("деплой"));
    assert_eq!(alias.rule_from, t("ltgkjq"));
    let contextual = plan("почему z", &dictionary, false).layout[0].clone();
    assert_eq!(contextual.from, t("z"));
    assert_eq!(contextual.rule_from, t("почему z"));

    *rule.borrow_mut() = Box::new(|from: &[u16], _: &[u16]| {
        if from == t("ltgkjq") || from == t("почему z") {
            Rule::Keep
        } else {
            Rule::Unknown
        }
    });
    check_plan("ltgkjq b", &dictionary, "ltgkjq b", false);
    check_plan("почему z", &dictionary, "почему z", false);
    *rule.borrow_mut() = Box::new(|_: &[u16], _: &[u16]| Rule::Unknown);

    let mixed = t("иногд дипсик иногд");
    let terms = match_glossary(&mixed, &personal, false);
    assert_eq!(
        proof_with_glossary(&mixed, &terms, |part| {
            proofread(part, typos, &no_guess, &Dictionary::new())
        }),
        t("иногда deepseek иногда")
    );
    assert_eq!(
        proofread(&fix("deepseek yt hfcgjpyfkjv"), typos, &no_guess, &empty_words),
        t("DeepSeek не распознало")
    );
    assert_eq!(
        proofread(&t("прверка,иногд приветствуеться !"), typos, &no_guess, &empty_words),
        t("проверка, иногда приветствуется!")
    );
    assert_eq!(
        proofread(&t("git /прверка `иногд` --path=иногд"), typos, &no_guess, &empty_words),
        t("git /прверка `иногд` --path=иногд")
    );

    let sample = t("оставит только иыпы алгоритм цель стравнить скорость нахождение одного и тогоже на карте 5070 и текущем железе на цпу и памяти 128 возьмем что то из 50 бита или подбери что то для опытов но что бы не более часа гонять гпу и цпу");
    let edited = proofread(&fix("оставит только иыпы алгоритм цель стравнить скорость нахождение одного и тогоже на карте 5070 и текущем железе на цпу и памяти 128 возьмем что то из 50 бита или подбери что то для опытов но что бы не более часа гонять гпу и цпу"), typos, &no_guess, &empty_words);
    for wanted in [
        "BSGS",
        "сравнить скорость нахождения",
        "того же",
        "CPU",
        "GPU",
        "что-то",
        "но чтобы",
    ] {
        assert!(edited.windows(t(wanted).len()).any(|w| w == t(wanted)), "missing {wanted}");
    }
    assert!(preserves_numbers(&sample, &edited));
    let mut extra = edited.clone();
    extra.extend(t(" 24"));
    assert!(!preserves_numbers(&sample, &extra));
    assert_eq!(
        proofread(&t("думаю что готово"), &glossary(&[("думаю что", "думаю, что")]), &no_guess, &empty_words),
        t("думаю, что готово")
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

    let reusable = learn_corrections(
        &t("пишу прверка снова и думаю что готово"),
        &t("сейчас пишу проверка снова и думаю, что готово"),
    );
    assert_eq!(reusable.get(&t("прверка")), Some(&t("проверка")));
    assert_eq!(reusable.get(&t("думаю что")), Some(&t("думаю, что")));
    assert_eq!(
        proofread(&t("думаю что прверка работает"), &reusable, &no_guess, &empty_words),
        t("думаю, что проверка работает")
    );
    assert_eq!(
        proofread(&t("Teh adress,please recieve it !"), typos, &no_guess, &empty_words),
        t("The adress, please receive it!")
    );
    assert_eq!(
        proofread(
            &t("docs: https://example.com/a,b `foo,bar` ./src/file,name"),
            typos,
            &no_guess,
            &empty_words
        ),
        t("docs: https://example.com/a,b `foo,bar` ./src/file,name")
    );
    let bilingual = learn_corrections(&t("recieve mesage потом ошипка"), &t("receive message потом ошибка"));
    assert_eq!(bilingual.get(&t("recieve")), Some(&t("receive")));
    assert_eq!(bilingual.get(&t("mesage")), Some(&t("message")));
    assert_eq!(bilingual.get(&t("ошипка")), Some(&t("ошибка")));
    assert!(learn_corrections(&t("deploy service"), &t("remove service")).is_empty());
    let commas = learn_corrections(&t("well yes today"), &t("well, yes today"));
    assert_eq!(commas.get(&t("well yes")), Some(&t("well, yes")));
    assert_eq!(
        proofread(&t("well yes again"), &commas, &no_guess, &empty_words),
        t("well, yes again")
    );
    let uncomma = learn_corrections(&t("well, yes today"), &t("well yes today"));
    assert_eq!(uncomma.get(&t("well, yes")), Some(&t("well yes")));
    assert_eq!(
        apply_changes(&t("Recieve logs"), &known_corrections(&t("Recieve logs"), &bilingual)),
        t("Receive logs")
    );

    let prefixes = rule_prefixes(&glossary(&[("teh", "the"), ("teh test", "the suite")]));
    assert_eq!(pending_rule_start(&t("run teh"), &prefixes), 4);
    assert_eq!(pending_rule_start(&t("run teh!"), &prefixes), NPOS);
    let quick = t("well,yes думаю что готово !");
    let live = known_corrections(&quick, &glossary(&[("думаю что", "думаю, что")]));
    assert_eq!(apply_changes(&quick, &live), t("well, yes думаю, что готово!"));
    assert_eq!(
        apply_changes(&apply_changes(&quick, &live), &inverse_changes(&live)),
        quick
    );
    assert!(known_corrections(&t("foo(a,b) src/file,name x=foo,bar `well,yes`"), &glossary(&[])).is_empty());
    assert_eq!(detect_topic(&t("исправить git rebase"), &Default::default()), "Git");
    assert_eq!(detect_topic(&t("docker образ"), &Default::default()), "Docker");
    assert!(detect_topic(&t("git docker"), &Default::default()).is_empty());
    assert!(detect_topic(&t("gitlab.io /git `docker`"), &Default::default()).is_empty());
    assert!(valid_topic_marker(&t("k8s")));
    assert!(valid_topic_marker(&t("Team-42")));
    assert!(!valid_topic_marker(&t("--flag")));
    let markers: macswitcher_core::phrase::TopicMarkers =
        [(t("k8s"), "Kubernetes".to_string())].into_iter().collect();
    assert_eq!(detect_topic(&t("исправить k8s"), &markers), "Kubernetes");
    assert!(valid_rule_source(&t("well, yes")));
    assert!(!valid_rule_source(&t("git --reset")));
    assert!(!valid_rule_source(&t("one two three four")));

    let visited = RefCell::new(Vec::<Text>::new());
    proofread(
        &t("thsi прверк tmux /prefx `commnd` --arg foo_bar"),
        &glossary(&[]),
        &|word| {
            visited.borrow_mut().push(word.to_vec());
            Text::new()
        },
        tools,
    );
    assert_eq!(*visited.borrow(), vec![t("thsi"), t("прверк")]);

    let visited = RefCell::new(Vec::<Text>::new());
    let grammar_out = check_grammar_runs(
        &t("we agree tmux мой ответ `we agree` /hello"),
        tools,
        &|part, english| {
            visited.borrow_mut().push(part.to_vec());
            if english { t("we agreed") } else { t("наш ответ") }
        },
    );
    assert_eq!(*visited.borrow(), vec![t("we agree"), t("мой ответ")]);
    assert_eq!(grammar_out, t("we agreed tmux наш ответ `we agree` /hello"));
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
        ("", "Посмотрите как устроена программа", "Посмотрите, как устроена программа"),
        ("", "он устал и всё же работает", "он устал и всё же работает"),
        ("", "посмотри как обычно", "посмотри как обычно"),
        ("", "`посмотри как сделан kit b dct;t что тоидет`", "`посмотри как сделан kit b dct;t что тоидет`"),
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
            assert_eq!(macswitcher_core::phrase::layout_character(&edits), Some('п' as u16));
        }
        if input == "ghtdtn ,мир" {
            assert_eq!(
                macswitcher_core::phrase::layout_character(&edits),
                Some('п' as u16)
            );
        }
        assert_eq!(String::from_utf16_lossy(&result), expected, "{input}");
        assert_eq!(
            apply_changes(&result, &inverse_changes(&edits)),
            line,
            "{input}"
        );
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
