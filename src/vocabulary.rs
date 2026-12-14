use crate::text::{Text, all, russian};
use std::collections::HashMap;
use std::sync::OnceLock;

const DATA: &[u8] = include_bytes!("../Resources/russian.fst");
static RUSSIAN: OnceLock<Option<fst::Set<&'static [u8]>>> = OnceLock::new();

fn russian_forms() -> Option<&'static fst::Set<&'static [u8]>> {
    RUSSIAN.get_or_init(|| fst::Set::new(DATA).ok()).as_ref()
}

pub fn russian_form_count() -> usize {
    russian_forms().map_or(0, |set| set.len())
}

pub fn contains_russian(word: &[u16]) -> bool {
    if !all(word, russian) {
        return false;
    }
    let Some(dictionary) = russian_forms() else {
        return false;
    };
    String::from_utf16(word).is_ok_and(|word| dictionary.contains(word))
}

/// Position of a word in its frequency list, starting at 1. The bundled
/// lists are sorted by use, so the rank is the weight of a reading.
static RANKS: OnceLock<HashMap<Text, u32>> = OnceLock::new();

/// Technical terms are rare in the subtitle corpora behind the lists but
/// common for the people who type them.
const TERM_RANK: u32 = 64;

pub fn rank(word: &[u16]) -> Option<u32> {
    RANKS.get()?.get(word).copied()
}

/// Resource names and parsing are shared by the bundled app and Cargo tests.
#[derive(Default)]
pub struct WordLists {
    pub words: crate::phrase::Dictionary,
    pub tools: crate::phrase::Dictionary,
    pub typos: crate::phrase::Replacements,
}

impl WordLists {
    pub fn load(read: impl Fn(&str, &str) -> Option<String>) -> Result<Self, String> {
        if russian_form_count() == 0 {
            return Err("invalid or empty russian.fst".into());
        }
        let mut data = Self::default();
        let mut ranks: HashMap<Text, u32> = HashMap::new();
        for name in ["en", "ru", "developer", "tools"] {
            let contents = read(name, "txt").ok_or_else(|| format!("{name}.txt is missing"))?;
            if contents.trim().is_empty() {
                return Err(format!("{name}.txt is empty"));
            }
            for (index, word) in contents.split_whitespace().enumerate() {
                let text: crate::text::Text = word.encode_utf16().collect();
                let position = if name == "en" || name == "ru" {
                    index as u32 + 1
                } else {
                    TERM_RANK
                };
                ranks
                    .entry(text.clone())
                    .and_modify(|rank| *rank = position.min(*rank))
                    .or_insert(position);
                if name == "tools" || (name == "developer" && word.bytes().any(|b| b.is_ascii_alphabetic())) {
                    data.tools.insert(text.clone());
                }
                data.words.insert(text);
            }
        }
        let rows = read("typos", "tsv").ok_or("typos.tsv is missing")?;
        for (i, row) in rows.lines().enumerate() {
            let (from, to) = row
                .split_once('\t')
                .ok_or_else(|| format!("typos.tsv line {}", i + 1))?;
            if from.is_empty()
                || to.is_empty()
                || to.contains('\t')
                || data
                    .typos
                    .insert(from.encode_utf16().collect(), to.encode_utf16().collect())
                    .is_some()
            {
                return Err(format!("invalid or duplicate rule in typos.tsv line {}", i + 1));
            }
        }
        if data.typos.is_empty() {
            return Err("typos.tsv is empty".into());
        }
        let _ = RANKS.set(ranks);
        Ok(data)
    }
}
