mod common;

use common::{resources, t};
use macswitcher_core::engine::{Key, Word};
use macswitcher_core::shortcuts::{Chord, KeyUse, key_use};
use macswitcher_core::text::lower;

fn typed(original: &str, alternate: &str) -> Word {
    let original = t(original);
    let alternate = t(alternate);
    assert_eq!(original.len(), alternate.len(), "invalid test fixture");
    let mut word = Word::default();
    for (index, (original, alternate)) in original.iter().zip(alternate.iter()).enumerate() {
        word.append(Key {
            code: index as u16,
            flags: 0,
            original: *original,
            alternate: *alternate,
        });
    }
    word
}

#[test]
fn engine_checks() {
    let data = resources();
    let words = &data.words;
    assert!(words.len() >= 60000, "both language dictionaries loaded");

    let hello = typed("ghbdtn", "привет");
    assert!(!typed("api/v1", "фзш.м1").can_flip(), "path and digit untouched");
    assert!(!typed("user_id", "гыук_шв").can_flip(), "identifier untouched");
    assert!(!typed("--force", "--ащксу").can_flip(), "CLI flag untouched");
    for command in ["tmux", "git", "ssh", "npm", "rg", "kubectl"] {
        assert!(words.contains(&t(command)), "programming term protected");
    }
    assert!(
        !words.contains(&t("утешен")) && words.contains(&t("entity")),
        "extended dictionary conflict fixture"
    );
    let mut hello = hello;
    hello.flip();
    assert!(hello.flipped() && hello.can_flip(), "undo available");
    hello.space();
    assert!(
        hello.trailing_space() && hello.can_flip(),
        "undo available after one space"
    );
    hello.flip();
    assert!(
        !hello.flipped() && hello.text(false) == t("ghbdtn"),
        "undo retained original text"
    );
    hello.space();
    assert!(
        !hello.can_flip() && hello.starts_new_word(),
        "second space clears prior word"
    );

    let mut hello = typed("ghbdt", "приве");
    hello.append(Key {
        code: 42,
        flags: 0,
        original: 'x' as u16,
        alternate: 'ч' as u16,
    });
    hello.backspace();
    hello.append(Key {
        code: 45,
        flags: 0,
        original: 'n' as u16,
        alternate: 'т' as u16,
    });
    hello.space();
    hello.backspace();
    assert!(
        hello.can_flip() && !hello.trailing_space(),
        "removing one trailing space"
    );
    hello.space();
    hello.append(Key {
        code: 1,
        flags: 0,
        original: 'j' as u16,
        alternate: 'о' as u16,
    });
    assert!(hello.text(false) == t("j"), "new token replaces pending word");
    hello.flip();
    hello.append(Key {
        code: 1,
        flags: 0,
        original: 'j' as u16,
        alternate: 'о' as u16,
    });
    assert!(!hello.can_flip(), "appending to a flipped word invalidates undo");
    hello.space();
    assert!(hello.starts_new_word(), "new boundary unblocks input");
    hello.append(Key {
        code: 40,
        flags: 0,
        original: 'ß' as u16,
        alternate: 0,
    });
    hello.append(Key {
        code: 1,
        flags: 0,
        original: 'n' as u16,
        alternate: 'т' as u16,
    });
    assert!(!hello.can_flip(), "unsupported key invalidates the whole token");
    hello.clear();
    for _ in 0..80 {
        hello.append(Key {
            code: 40,
            flags: 0,
            original: 'a' as u16,
            alternate: 'ф' as u16,
        });
    }
    assert!(
        !hello.can_flip() && hello.keys().is_empty(),
        "oversized token discarded"
    );
    hello.clear();
    assert!(
        hello.starts_new_word() && !hello.can_flip(),
        "reset invalidates the insertion point"
    );
    assert!(
        lower(&t("ЁЖАЗAZ")) == t("ёжазaz"),
        "Cyrillic and ASCII case normalization"
    );

    let fix = Chord {
        code: 49,
        modifiers: 3,
    };
    let prefix = Chord {
        code: 11,
        modifiers: 1,
    };
    let custom = Chord {
        code: 7,
        modifiers: 4,
    };
    let letter = Chord {
        code: 8,
        modifiers: 0,
    };
    let paste = Chord {
        code: 9,
        modifiers: 8,
    };
    assert_eq!(
        key_use(prefix, fix, true, false, true, true),
        KeyUse::Prefix,
        "terminal prefix passes through"
    );
    assert_eq!(
        key_use(custom, fix, true, false, true, true),
        KeyUse::Prefix,
        "custom prefix passes through"
    );
    assert_eq!(
        key_use(letter, fix, true, true, false, false),
        KeyUse::PrefixCommand,
        "tmux command is not text"
    );
    assert_eq!(
        key_use(fix, fix, true, true, false, true),
        KeyUse::PrefixCommand,
        "tmux prefix has priority over correction"
    );
    assert_eq!(
        key_use(paste, fix, false, false, false, true),
        KeyUse::Shortcut,
        "native editing shortcut passes through"
    );
    assert_eq!(
        key_use(prefix, fix, false, false, true, true),
        KeyUse::Shortcut,
        "ordinary app keeps Control-B"
    );
    assert_eq!(
        key_use(fix, fix, true, false, false, true),
        KeyUse::Correction,
        "chosen shortcut corrects"
    );
    assert_eq!(
        key_use(letter, fix, true, false, false, false),
        KeyUse::Text,
        "ordinary terminal input"
    );
}
