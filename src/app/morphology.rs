//! Local word-form evidence from the macOS Natural Language framework.
use super::platform::{ns_str, text};
use macswitcher_core::phrase::Dictionary;
use macswitcher_core::text::{Text, all, english, russian};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSArray, NSRange, NSString};

#[link(name = "NaturalLanguage", kind = "framework")]
unsafe extern "C" {
    static NLTagSchemeLemma: &'static NSString;
    static NLLanguageEnglish: &'static NSString;
    static NLLanguageRussian: &'static NSString;
}

pub struct Morphology {
    tagger: Retained<AnyObject>,
    english: bool,
    russian: bool,
}

impl Morphology {
    pub fn new() -> Self {
        // NLTokenUnitWord is zero. Keep the tagger on the app's event-loop thread.
        unsafe {
            let scheme = NLTagSchemeLemma;
            let available = |language: &NSString| {
                let schemes: Retained<NSArray<NSString>> =
                    msg_send![class!(NLTagger), availableTagSchemesForUnit: 0isize, language: language];
                schemes.containsObject(scheme)
            };
            let schemes = NSArray::from_slice(&[scheme]);
            let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class!(NLTagger), alloc];
            let tagger = msg_send![alloc, initWithTagSchemes: &*schemes];
            let morphology = Self {
                tagger,
                english: available(NLLanguageEnglish),
                russian: available(NLLanguageRussian),
            };
            // Load supported models before installing the keyboard tap.
            for word in ["working", "работали"] {
                morphology.lemma(&word.encode_utf16().collect::<Text>());
            }
            morphology
        }
    }

    pub fn lemma(&self, word: &[u16]) -> Option<Text> {
        if !(3..=32).contains(&word.len()) {
            return None;
        }
        unsafe {
            let lang = if self.english && all(word, english) {
                NLLanguageEnglish
            } else if self.russian && all(word, russian) {
                NLLanguageRussian
            } else {
                return None;
            };
            let value = ns_str(&String::from_utf16(word).ok()?);
            let _: () = msg_send![&*self.tagger, setString: &*value];
            let _: () = msg_send![&*self.tagger, setLanguage: lang, range: NSRange::new(0, word.len())];
            let lemma: Option<Retained<NSString>> = msg_send![&*self.tagger, tagAtIndex: 0usize,
                unit: 0isize, scheme: NLTagSchemeLemma, tokenRange: std::ptr::null_mut::<NSRange>()];
            let _: () = msg_send![&*self.tagger, setString: std::ptr::null::<NSString>()];
            lemma.map(|s| text(&s))
        }
    }

    /// An inflected English or Russian form whose base word is in the lists.
    pub fn known_form(&self, word: &[u16], words: &Dictionary) -> bool {
        word.len() >= 5
            && self
                .lemma(word)
                .is_some_and(|lemma| lemma != word && words.contains(&lemma))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use macswitcher_core::phrase::{
        InputStyle, apply_changes, combine_changes, plan_input, spelling_suggestion,
    };
    use macswitcher_core::vocabulary::WordLists;

    fn t(s: &str) -> Text {
        s.encode_utf16().collect()
    }

    /// Second contour: a form missing from the frequency lists is accepted
    /// once the system lemmatizer finds its base word there.
    #[test]
    fn second_contour_confirms_rare_forms_in_both_languages() {
        let morphology = Morphology::new();
        let data =
            WordLists::load(|name, ext| std::fs::read_to_string(format!("Resources/{name}.{ext}")).ok())
                .unwrap();
        println!(
            "models: english={} russian={}",
            morphology.english, morphology.russian
        );
        for (language, available, forms) in [
            (
                "english",
                morphology.english,
                ["repositories", "debugged", "refactoring"],
            ),
            (
                "russian",
                morphology.russian,
                ["работавшими", "переключившись", "закоммитил"],
            ),
        ] {
            for form in forms {
                let word = t(form);
                println!(
                    "{language} {form}: listed={} lemma={:?} known_form={}",
                    data.words.contains(&word),
                    morphology.lemma(&word).map(|l| String::from_utf16_lossy(&l)),
                    morphology.known_form(&word, &data.words)
                );
            }
            if !available {
                continue;
            }
            let word = t(forms[0]);
            assert!(
                data.words.contains(&word) || morphology.known_form(&word, &data.words),
                "{language}: {}",
                forms[0]
            );
        }
        // A real word is never "confirmed" from gibberish.
        for junk in ["ghbdtn", "руддщ", "куззщышещкшуы", "hfcgjpyfkjv"] {
            assert!(!morphology.known_form(&t(junk), &data.words), "{junk}");
        }
    }

    #[test]
    fn native_models_and_live_planner() {
        let morphology = Morphology::new();
        let data =
            WordLists::load(|name, ext| std::fs::read_to_string(format!("Resources/{name}.{ext}")).ok())
                .unwrap();
        let lemma = |word: &[u16]| morphology.lemma(word);
        let guess = |word: &[u16]| spelling_suggestion(word, &data.words, &lemma);
        let correct = |s: &str| {
            let line = t(s);
            let plan = plan_input(
                &line,
                Vec::new(),
                &Default::default(),
                &data.typos,
                InputStyle::Prose {
                    preceding: &[],
                    guess: &guess,
                    lemma: &lemma,
                },
                true,
            );
            String::from_utf16(&apply_changes(&line, &combine_changes(plan.layout, &plan.terms))).unwrap()
        };
        if morphology.english {
            for (word, base) in [
                ("repositories", "repository"),
                ("debugged", "debug"),
                ("went", "go"),
            ] {
                assert_eq!(lemma(&t(word)), Some(t(base)), "{word}");
            }
            assert!(morphology.known_form(&t("repositories"), &data.words));
            assert_eq!(correct("repositoreis"), "repositories");
        }
        if morphology.russian {
            assert_eq!(lemma(&t("преподавателями")), Some(t("преподаватель")));
            assert_eq!(correct("Я думал что он прав"), "Я думал, что он прав");
            assert_eq!(correct("я дулал что он прав"), "я думал, что он прав");
        }
        for (input, expected) in [
            ("Коректировку нужно провреить", "Корректировку нужно проверить"),
            ("програма не работатет", "программа не работает"),
            ("привт", "привет"),
            ("хочю зделать", "хочу сделать"),
            ("запускаеться", "запускается"),
            ("commmit", "commit"),
            ("exampel", "example"),
            ("exmple", "example"),
            (
                "/привт --привт test_id `commmit`",
                "/привт --привт test_id `commmit`",
            ),
            ("Проблеммами", "Проблемами"),
            ("рабоат долее", "работа долее"),
            ("Превет,мир !", "Привет, мир!"),
            ("hello,wrold!", "hello, world!"),
            ("recieved", "received"),
            ("я знаю что-то", "я знаю что-то"),
            (
                "посмотри как сделан kit и всеже что тоидет не так",
                "посмотри, как сделан kit, и всё же что-то идёт не так",
            ),
        ] {
            assert_eq!(correct(input), expected, "{input}");
        }
    }

    #[test]
    fn reference_word_forms_and_contextual_layout() {
        use macswitcher_core::{
            layout::Rule,
            phrase::{CharMap, layout_changes_with_forms},
            vocabulary::contains_russian,
        };
        let morphology = Morphology::new();
        let data =
            WordLists::load(|name, ext| std::fs::read_to_string(format!("Resources/{name}.{ext}")).ok())
                .unwrap();
        for word in "шьёт щук вёл ёлки съёмками работавшими преподавателями ребёнком детьми шедший бегущая долее проблемами пишешь долгосрочными настройками".split_whitespace() {
            assert!(contains_russian(&t(word)), "{word}");
        }
        if !morphology.english {
            return;
        }
        let form = |w: &[u16]| morphology.known_form(w, &data.words);
        for word in "children went mice written wolves running indices repositories debugged deployments reconfigured troubleshooting transpositions studies working feet".split_whitespace() {
            assert!(data.words.contains(&t(word)) || form(&t(word)), "{word}");
        }
        let mut map = CharMap::new();
        for (en, ru) in "qwertyuiop[]asdfghjkl;'zxcvbnm,."
            .encode_utf16()
            .zip("йцукенгшщзхъфывапролджэячсмитьбю".encode_utf16())
        {
            map.insert(en, ru);
            map.insert(ru, en);
        }
        // Exercise completion without a prior layout edit masking the decoded fallback.
        assert!(form(&t("directories")));
        let lemma = |w: &[u16]| morphology.lemma(w);
        let guess = |w: &[u16]| spelling_suggestion(w, &data.words, &lemma);
        let decoded_keys: Text = t("directories").into_iter().map(|c| map[&c]).collect();
        for last in [t("directories"), decoded_keys] {
            let line = [t("please check these "), last].concat();
            let mut plan = plan_input(
                &line,
                vec![],
                &Default::default(),
                &data.typos,
                InputStyle::Prose {
                    preceding: &[],
                    guess: &guess,
                    lemma: &lemma,
                },
                true,
            );
            macswitcher_core::candidates::Candidates {
                map: &map,
                words: &data.words,
                tools: &data.tools,
                personal: &Default::default(),
                known_form: &form,
            }
            .complete(&line, &mut plan, &guess);
            assert_eq!(
                String::from_utf16_lossy(&apply_changes(&line, &plan.terms.edits)),
                String::from_utf16_lossy(&line)
            );
        }
        let wrong: Text = t("repositories").into_iter().map(|c| map[&c]).collect();
        let convert = |line: &[u16]| {
            layout_changes_with_forms(
                line,
                &map,
                &data.words,
                &data.tools,
                &data.typos,
                &|_, _| Rule::Unknown,
                &Default::default(),
                &form,
                false,
            )
        };
        // The lemmatizer confirms the form, so it no longer needs a neighbour.
        assert_eq!(apply_changes(&wrong, &convert(&wrong)), t("repositories"));
        let phrase = [t("these "), wrong].concat();
        assert_eq!(apply_changes(&phrase, &convert(&phrase)), t("these repositories"));
    }

    #[test]
    #[ignore = "release planner benchmark, run with --ignored --nocapture"]
    fn planner_latency() {
        use macswitcher_core::layout::Rule;
        use macswitcher_core::phrase::{CharMap, Glossary, glossary_words, layout_changes_with_forms};
        use std::{hint::black_box, time::Instant};

        let data =
            WordLists::load(|name, ext| std::fs::read_to_string(format!("Resources/{name}.{ext}")).ok())
                .unwrap();
        let morphology = Morphology::new();
        let lemma = |w: &[u16]| morphology.lemma(w);
        let guess = |w: &[u16]| spelling_suggestion(w, &data.words, &lemma);
        let glossary = Glossary::from([(t("пуш"), t("push"))]);
        let personal = glossary_words(&glossary);
        let mut map = CharMap::new();
        for (en, ru) in "qwertyuiop[]asdfghjkl;'zxcvbnm,."
            .encode_utf16()
            .zip("йцукенгшщзхъфывапролджэячсмитьбю".encode_utf16())
        {
            map.insert(en, ru);
            map.insert(ru, en);
        }
        let long = "обсуждаем repositories проверяем repositoreis ".repeat(6);
        for (label, sample, prose) in [
            ("prose", "я дулал что он написал hello,wrold", true),
            ("long prose", long.trim_end(), true),
            ("spelling", "коректировку нужно провреить exmple", true),
            ("alternate", "сегодня нужно снова ghjdhtbnm", true),
            ("two edits", "сегодня нужно снова byajvhfbwz", true),
            ("terminal", "начинаем проверку пуш", false),
        ] {
            let input: Text = sample.encode_utf16().take(256).collect();
            let mut timings = Vec::new();
            for _ in 0..1000 {
                let start = Instant::now();
                objc2::rc::autoreleasepool(|_| {
                    let layout = layout_changes_with_forms(
                        &input,
                        &map,
                        &data.words,
                        &data.tools,
                        &data.typos,
                        &|_, _| Rule::Unknown,
                        &personal,
                        &|w| morphology.known_form(w, &data.words),
                        !prose,
                    );
                    let style = if prose {
                        InputStyle::Prose {
                            preceding: &[],
                            guess: &guess,
                            lemma: &lemma,
                        }
                    } else {
                        InputStyle::Literal
                    };
                    let mut plan = plan_input(&input, layout, &glossary, &data.typos, style, true);
                    if prose {
                        macswitcher_core::candidates::Candidates {
                            map: &map,
                            words: &data.words,
                            tools: &data.tools,
                            personal: &personal,
                            known_form: &|w| morphology.known_form(w, &data.words),
                        }
                        .complete(&input, &mut plan, &guess);
                        if label == "alternate" {
                            assert_eq!(plan.terms.edits.last().unwrap().to, t("проверить"));
                        }
                        if label == "two edits" {
                            assert_eq!(plan.terms.edits.last().unwrap().to, t("информация"));
                        }
                    }
                    black_box(combine_changes(plan.layout, &plan.terms));
                });
                timings.push(start.elapsed());
            }
            timings.sort_unstable();
            println!(
                "{label} ({} UTF-16): p50 {:?}, p95 {:?}, p99 {:?}",
                input.len(),
                timings[499],
                timings[949],
                timings[989]
            );
        }
    }
}
