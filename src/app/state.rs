//! Shared application state and the small helpers the original Objective-C++
//! delegate kept in instance variables.

use crate::app::focus::Focus;
use crate::app::layouts::Layouts;
use crate::app::platform::*;
use crate::app::shortcuts::Shortcuts;
use macswitcher_core::engine::{Dictionary, Rule, Word};
use macswitcher_core::phrase::{
    Glossary, InputBoundaries, Replacements, glossary_key, layout_changes_with_forms, valid_glossary_target,
};
use macswitcher_core::text::{Change, Text};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::runtime::ProtocolObject;
use objc2::{class, msg_send};
use objc2_app_kit::NSPasteboardWriting;
use objc2_foundation::{NSArray, NSString, NSUserDefaults};
use std::cell::{OnceCell, RefCell};

#[derive(Default)]
pub struct GlossaryWindow {
    pub table: Option<Retained<AnyObject>>,
    pub edit: Option<Retained<AnyObject>>,
    pub remove: Option<Retained<AnyObject>>,
    pub keys: Vec<Text>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TerminalPhase {
    FindSource,
    Paste,
    Verify,
    EraseOriginal,
    ConfirmErase,
    ConfirmRestore,
}

pub struct TerminalJob {
    pub edit: macswitcher_core::terminal::TerminalEdit,
    pub phase: TerminalPhase,
    pub deadline: f64,
    pub had_caret_at_end: bool,
    pub observed_motion: bool,
    pub probe: u16,
    pub moved_at: f64,
    pub use_ax_value: bool,
    pub menu_item: Option<CFTypeRef>,
    pub before: Text,
    pub after: Text,
    pub left: Vec<CGEventRef>,
    pub right: Vec<CGEventRef>,
    pub erase: Vec<CGEventRef>,
    pub erase_inserted: Vec<CGEventRef>,
    pub paste_keys: Vec<CGEventRef>,
    pub probe_delete: Vec<CGEventRef>,
    pub pid: i32,
    pub focus: Focus,
    pub bundle: Option<String>,
    pub completion: Option<AppliedEdit>,
}

pub struct AppliedEdit {
    pub recent: Text,
    pub boundaries: InputBoundaries,
    pub changes: Vec<Change>,
    pub undo: bool,
    pub delimiter: bool,
}

pub struct App {
    pub layouts: Layouts,
    pub shortcuts: Shortcuts,
    pub glossary: Glossary,
    pub personal_words: Dictionary,
    pub morphology: crate::app::morphology::Morphology,
    pub words: Dictionary,
    pub tools: Dictionary,
    pub typos: Replacements,
    pub recent: Text,
    pub boundaries: InputBoundaries,
    pub last_line: Text,
    pub last_changes: Vec<Change>,
    pub pending_input_switch: Option<String>,
    pub prefix_original: Option<String>,
    pub prefix_latin: Option<String>,
    pub prefix_code: u16,
    pub prefix_owner: i32,
    pub saved_clipboard: Option<Retained<NSArray<ProtocolObject<dyn NSPasteboardWriting>>>>,
    pub paste_generation: isize,
    pub terminal_timer: Option<Retained<AnyObject>>,
    pub terminal_job: Option<TerminalJob>,
    pub terminal_keys: Vec<CGEventRef>,
    pub terminal_pid: i32,
    pub terminal_warning: bool,
    pub pid: i32,
    pub keyboard: u32,
    pub last_key: f64,
    pub paused: bool,
    pub spelling_enabled: bool,
    pub language: macswitcher_core::candidates::LanguageProfile,
    pub saved_balance: isize,
    pub swallow_key_up: i32,
    pub prefix: bool,
    pub status_item: Option<Retained<AnyObject>>,
    pub menu: Option<Retained<AnyObject>>,
    pub tap: CGEventTapRef,
    /// Set while the tap callback runs; replays then keep their typed order.
    pub tap_proxy: CGEventTapProxy,
    pub tap_source: CFTypeRef,
    pub timer: Option<Retained<AnyObject>>,
    pub glossary_window: GlossaryWindow,
    pub starting_source: Option<String>,
    pub starting_other: Option<String>,
    pub word: Word,
    pub focus: Option<Focus>,
    pub delegate: Option<Retained<AnyObject>>,
}

thread_local! {
    static APP: OnceCell<RefCell<App>> = const { OnceCell::new() };
}

pub fn with_app<T>(callback: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|slot| {
        let mut state = slot.get()?.try_borrow_mut().ok()?;
        Some(callback(&mut state))
    })
}

pub fn install(state: App) {
    APP.with(|slot| assert!(slot.set(RefCell::new(state)).is_ok()));
}

#[cfg(test)]
#[test]
fn diagnostics_require_explicit_opt_in() {
    for value in [None, Some("0"), Some("false"), Some("")] {
        assert!(!diagnostics_enabled(value));
    }
    assert!(diagnostics_enabled(Some("1")));
}

fn diagnostics_enabled(value: Option<&str>) -> bool {
    value == Some("1")
}

pub fn diagnostics_active() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| diagnostics_enabled(std::env::var("MACSWITCHER_DEBUG").ok().as_deref()));
    *ENABLED
}

pub fn log(message: &str) {
    if !diagnostics_active() {
        return;
    }
    // Never wait for filesystem I/O or an unbounded backlog inside the tap.
    static LOG: std::sync::OnceLock<std::sync::mpsc::SyncSender<String>> = std::sync::OnceLock::new();
    let sender = LOG.get_or_init(|| {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<String>(128);
        let _ = std::thread::Builder::new()
            .name("diagnostics".into())
            .spawn(move || {
                for line in receiver {
                    write_log(&line);
                }
            });
        sender
    });
    let _ = sender.try_send(format!("[{:.3}] {message}", monotonic()));
}

fn write_log(message: &str) {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let directory = std::path::Path::new(&home).join("Library/Application Support/MacSwitcher");
    let _ = std::fs::create_dir_all(&directory);
    let path = directory.join("debug.log");
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 1_000_000) {
        let _ = std::fs::write(&path, "");
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{message}");
    }
}

pub fn monotonic() -> f64 {
    unsafe {
        let process: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
        msg_send![process, systemUptime]
    }
}

pub fn secure_input() -> bool {
    // SAFETY: Carbon query without arguments.
    unsafe { IsSecureEventInputEnabled() }
}

impl App {
    pub fn changes(&mut self, line: &[u16], strict: bool) -> Vec<Change> {
        if self.layouts.other_id().is_none() {
            return Vec::new();
        }
        let keyboard = if self.keyboard != 0 {
            self.keyboard
        } else {
            // SAFETY: Carbon keyboard type query.
            unsafe { LMGetKbdType() }
        };
        let map = self.layouts.character_map(keyboard);
        layout_changes_with_forms(
            line,
            map,
            &self.words,
            &self.tools,
            &self.typos,
            &|_, _| Rule::Unknown,
            &self.personal_words,
            // Second contour, in every app: asked only for readings the
            // frequency lists do not know.
            &|word| self.morphology.known_form(word, &self.words),
            strict,
        )
    }

    pub fn reset(&mut self) {
        self.cancel_terminal();
        self.restore_prefix_layout();
        self.word.clear();
        self.recent.clear();
        self.boundaries = Default::default();
        self.last_line.clear();
        self.last_changes.clear();
        self.pending_input_switch = None;
        self.focus = None;
        self.starting_source = None;
        self.starting_other = None;
        self.prefix = false;
        self.last_key = 0.0;
    }

    pub fn restore_prefix_layout(&mut self) {
        let Some(original) = self.prefix_original.take() else {
            return;
        };
        let latin = self.prefix_latin.take();
        let owner = self.prefix_owner;
        let frontmost = frontmost_pid();
        if frontmost == owner {
            self.layouts.refresh();
            if self.layouts.source_id() == latin && self.layouts.other_id() == Some(original.clone()) {
                self.layouts.select_other();
            }
        }
    }
}

pub fn text_from_str(value: &str) -> Text {
    value.encode_utf16().collect()
}

fn resource_path(bundle: *mut AnyObject, name: &str, extension: &str) -> Option<String> {
    unsafe {
        let url: *mut AnyObject = msg_send![
            bundle,
            URLForResource: &*ns_str(name),
            withExtension: &*ns_str(extension)
        ];
        if url.is_null() {
            return None;
        }
        let path: *mut NSString = msg_send![url, path];
        if path.is_null() {
            None
        } else {
            Some((*path).to_string())
        }
    }
}

pub fn bundled_word_lists() -> Result<macswitcher_core::vocabulary::WordLists, String> {
    let bundle: *mut AnyObject = unsafe { msg_send![class!(NSBundle), mainBundle] };
    macswitcher_core::vocabulary::WordLists::load(|name, ext| resource_text(bundle, name, ext))
}

fn resource_text(bundle: *mut AnyObject, name: &str, extension: &str) -> Option<String> {
    let path = resource_path(bundle, name, extension)?;
    std::fs::read_to_string(path).ok()
}

pub fn resource_file(bundle: *mut AnyObject, name: &str, extension: &str) -> Option<String> {
    resource_path(bundle, name, extension)
}

pub fn frontmost_pid() -> i32 {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            0
        } else {
            msg_send![app, processIdentifier]
        }
    }
}

pub fn frontmost_app() -> Option<Retained<AnyObject>> {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() {
            None
        } else {
            Retained::retain(app)
        }
    }
}

pub fn own_pid() -> i32 {
    unsafe {
        let process: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
        msg_send![process, processIdentifier]
    }
}

pub fn load_glossary() -> Glossary {
    let defaults = NSUserDefaults::standardUserDefaults();
    let mut result = Glossary::new();
    if let Some(saved) = defaults.dictionaryForKey(&ns_str("personalDictionary")) {
        for key in saved.keys() {
            let Some(value) = saved.objectForKey(&key) else {
                continue;
            };
            let normal = glossary_key(&text_from_str(&key.to_string()));
            let Some(target_value) = value.downcast::<NSString>().ok() else {
                continue;
            };
            let target = text_from_str(&target_value.to_string());
            if !normal.is_empty() && valid_glossary_target(&target) {
                result.insert(normal, target);
            }
        }
        return result;
    }
    for (key, value) in [
        ("пуш", "push"),
        ("комит", "commit"),
        ("коммит", "commit"),
        ("деплой", "deploy"),
    ] {
        result.insert(text_from_str(key), text_from_str(value));
    }
    result
}
