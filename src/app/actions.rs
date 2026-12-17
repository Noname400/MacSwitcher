//! Event-tap handling helpers: single-word and whole-line rewriting, clipboard
//! staging and the asynchronous terminal replacement.

use crate::app::focus::{Focus, SuffixEdit, is_terminal, manual_by_default};
use crate::app::platform::*;
use crate::app::state::{
    App, AppliedEdit, TerminalJob, TerminalPhase, frontmost_pid, monotonic, secure_input, with_app,
};
use macswitcher_core::phrase::{
    EditKind, InputStyle, NPOS, PhrasePlan, Text, apply_changes, combine_changes, inverse_changes,
    layout_character, plan_input, spelling_suggestion,
};
use macswitcher_core::terminal::{TerminalEdit, can_retype_glossary_word};
use macswitcher_core::text::CLAUSE_MARKS;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem, NSPasteboardTypeString, NSPasteboardWriting,
};
use objc2_foundation::NSArray;

pub const EVENT_TAG: i64 = 0x004D_5357_5255_454E;
pub const REPLAY_TAG: i64 = 0x4D53_5251_0000_0000;
pub const COMMAND_FLAGS: u64 = K_CG_EVENT_FLAG_COMMAND | K_CG_EVENT_FLAG_ALTERNATE | K_CG_EVENT_FLAG_CONTROL;
pub const CASE_FLAGS: u64 = K_CG_EVENT_FLAG_SHIFT | K_CG_EVENT_FLAG_ALPHA_SHIFT;

// A delayed selection may land on the first Backspace. Never erase by
// count in the Hermes composer, even when AX temporarily disappears.
fn allow_key_retype(bundle: Option<&str>) -> bool {
    bundle != Some("com.nousresearch.hermes")
}

fn retype_target(bundle: Option<&str>, caret: bool, suffix_verified: bool) -> bool {
    matches!(bundle, Some("org.tabby" | "com.google.Chrome")) && caret && suffix_verified
}

fn rollback_retype(
    matched: bool,
    previous: Option<&str>,
    target: Option<&str>,
    (active, other): (Option<&str>, Option<&str>),
    pid: i32,
    frontmost: i32,
    secure: bool,
) -> bool {
    !matched
        && !secure
        && pid == frontmost
        && previous.is_some()
        && target.is_some()
        && previous != target
        && active == target
        && other == previous
}

fn select_retype_source(
    previous: Option<&str>,
    refreshed: Option<&str>,
    select: impl FnOnce() -> bool,
) -> bool {
    previous.is_some() && previous == refreshed && select()
}

fn prepare_retype(
    layouts: &mut crate::app::layouts::Layouts,
    pid: i32,
    select: impl FnOnce(&mut crate::app::layouts::Layouts) -> bool,
    revalidate: impl FnOnce() -> bool,
) -> bool {
    let previous = layouts.source_id();
    layouts.refresh();
    if previous != layouts.source_id() || secure_input() || frontmost_pid() != pid || !select(layouts) {
        return false;
    }
    let target = layouts.source_id();
    let matched = revalidate();
    if !matched && previous != target {
        // A failed refresh leaves the cached source intact. Require a fresh
        // read before undoing a switch, never a blind toggle after AX calls.
        layouts.invalidate();
        layouts.refresh();
        if rollback_retype(
            matched,
            previous.as_deref(),
            target.as_deref(),
            (layouts.source_id().as_deref(), layouts.other_id().as_deref()),
            pid,
            frontmost_pid(),
            secure_input(),
        ) {
            layouts.select_other();
        }
    }
    matched
}

fn still_matches(original: &Focus, bundle: Option<&str>, suffix: &str, automatic: bool) -> bool {
    let pid = original.pid();
    !secure_input()
        && frontmost_pid() == pid
        && Focus::capture(pid, bundle, crate::app::state::own_pid())
            .is_some_and(|fresh| original.matches(&fresh) && fresh.can_replace(suffix, automatic))
        && !secure_input()
        && frontmost_pid() == pid
}

// Only an ordered Unicode event can safely precede the physical Space.
// AX and paste can leave the source selected, so carry the delimiter with
// the edit. Manual edits and undo already carry their exact suffix.
pub(super) fn field_payload(mut after: String, automatic: bool, terminal: bool) -> (String, bool) {
    let consume_space = automatic && (terminal || !fits_unicode_event(&after));
    if consume_space {
        after.push(' ');
    }
    (after, consume_space)
}

fn source_wait(tabby_window: bool) -> f64 {
    if tabby_window { 0.072 } else { 0.35 }
}

pub fn add_key_pair(
    events: &mut Vec<CGEventRef>,
    code: u16,
    flags: u64,
    character: u16,
    keyboard: u32,
) -> bool {
    for down in [true, false] {
        // SAFETY: creating a synthetic keyboard event.
        let key = unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), code, down) };
        if key.is_null() {
            return false;
        }
        unsafe {
            CGEventSetFlags(key, flags);
            CGEventSetIntegerValueField(key, K_CG_EVENT_SOURCE_USER_DATA, EVENT_TAG);
            CGEventSetIntegerValueField(key, K_CG_KEYBOARD_EVENT_KEYBOARD_TYPE, keyboard as i64);
            if character != 0 {
                CGEventKeyboardSetUnicodeString(key, 1, &character);
            }
        }
        events.push(key);
    }
    true
}

pub fn post_keys(keys: &[CGEventRef], pid: i32) {
    for key in keys {
        unsafe { CGEventPostToPid(pid, *key) };
    }
}

// Insert the complete edit at the callback handling its delimiter. Physical
// key events already waiting at this tap follow the synthetic events.
fn post_from_tap(proxy: CGEventTapProxy, pid: i32, events: &[CGEventRef]) {
    for &event in events {
        unsafe {
            CGEventSetIntegerValueField(event, K_CG_EVENT_TARGET_UNIX_PROCESS_ID, i64::from(pid));
            CGEventTapPostEvent(proxy, event);
        }
    }
}

// A spacing correction can replace just the marks, with no word at all.
// Keep these small edits in the key stream, ahead of the physical Space.
pub(super) fn fits_unicode_event(value: &str) -> bool {
    let token = value.strip_suffix(' ').unwrap_or(value);
    let word = token.trim_end_matches(|c: char| CLAUSE_MARKS.contains(c));
    !token.is_empty()
        && (!word.is_empty() || token == value)
        && value.encode_utf16().count() <= 20
        && word
            .chars()
            .all(|c| c.is_ascii_alphabetic() || matches!(c, 'А'..='я' | 'ё' | 'Ё'))
}

fn short_text_events(value: &str, keyboard: u32) -> Option<Vec<CGEventRef>> {
    if !fits_unicode_event(value) {
        return None;
    }
    let text: Text = value.encode_utf16().collect();
    let mut keys = Vec::new();
    if !add_key_pair(&mut keys, KVK_SPACE, 0, 0, keyboard) {
        release_events(keys);
        return None;
    }
    // Only the down event carries text. The up event releases the carrier key.
    unsafe { CGEventKeyboardSetUnicodeString(keys[0], text.len(), text.as_ptr()) };
    Some(keys)
}

fn field_input(
    text: &str,
    keyboard: u32,
    direct: Option<Vec<CGEventRef>>,
    stage_clipboard: impl FnOnce(&str) -> bool,
) -> Option<(Vec<CGEventRef>, bool)> {
    if let Some(keys) = direct {
        return Some((keys, false));
    }
    // A failed Unicode event cannot become a paste: its payload omits Space.
    if fits_unicode_event(text) {
        return None;
    }
    let mut keys = Vec::new();
    if !add_key_pair(&mut keys, KVK_ANSI_V, K_CG_EVENT_FLAG_COMMAND, 0, keyboard) || !stage_clipboard(text) {
        release_events(keys);
        return None;
    }
    Some((keys, true))
}

pub fn release_events(events: Vec<CGEventRef>) {
    for event in events {
        cf_release(event);
    }
}

pub fn text16(value: &objc2_foundation::NSString) -> Text {
    crate::app::platform::text(value)
}

pub fn text_string(value: &[u16]) -> String {
    String::from_utf16_lossy(value)
}

impl Drop for TerminalJob {
    fn drop(&mut self) {
        for events in [
            &self.left,
            &self.right,
            &self.erase,
            &self.erase_inserted,
            &self.paste_keys,
            &self.probe_delete,
        ] {
            for &event in events {
                cf_release(event);
            }
        }
        if let Some(item) = self.menu_item {
            cf_release(item);
        }
    }
}

impl TerminalJob {
    /// The terminal is still frontmost but did not answer the accessibility
    /// query in time (busy printing output). Not a focus change.
    fn focus_unknown(&self) -> bool {
        frontmost_pid() == self.pid
            && !secure_input()
            && matches!(
                Focus::checked_capture(self.pid, self.bundle.as_deref(), crate::app::state::own_pid()),
                Ok(None)
            )
    }

    fn focused(&self) -> bool {
        frontmost_pid() == self.pid
            && !secure_input()
            && Focus::capture(self.pid, self.bundle.as_deref(), crate::app::state::own_pid())
                .is_some_and(|fresh| self.focus.matches(&fresh))
    }

    fn screen(&mut self) -> Option<(Text, usize)> {
        let snapshot = if self.use_ax_value {
            self.focus.terminal_value_with_caret()
        } else {
            self.focus.terminal_screen_with_caret()
        };
        snapshot.map(|(screen, caret)| (text16(&screen), caret))
    }

    fn restore_line(&self, screen: &[u16], caret: usize) -> bool {
        let start = self.edit.start();
        let inserted_end = start + self.after.len();
        if self.phase == TerminalPhase::Verify
            && caret == inserted_end
            && self.after.iter().all(|&unit| unit <= 0x7f)
            && self.edit.paste_visible(screen)
        {
            post_keys(&self.erase_inserted, self.pid);
            post_keys(&self.right, self.pid);
            true
        } else if self.phase == TerminalPhase::Paste && caret == start && self.edit.original_visible(screen) {
            post_keys(&self.right, self.pid);
            true
        } else {
            false
        }
    }

    fn advance(&mut self, phase: TerminalPhase) {
        self.phase = phase;
        self.deadline = monotonic() + 1.0;
    }
}

fn clipboard_snapshot(
    items: Option<Retained<NSArray<NSPasteboardItem>>>,
) -> Option<Retained<NSArray<ProtocolObject<dyn NSPasteboardWriting>>>> {
    // nil means retrieval failed, not that the clipboard was empty.
    let items = items?;
    let mut remaining = 8 * 1024 * 1024usize;
    let mut snapshot = Vec::new();
    let concealed = ns_str("org.nspasteboard.ConcealedType");
    for old in items.iter() {
        let types = old.types();
        if types.is_empty() || types.iter().any(|kind| *kind == *concealed) {
            return None;
        }
        let copy = NSPasteboardItem::new();
        for kind in types.iter() {
            let data = old.dataForType(&kind)?;
            remaining = remaining.checked_sub(data.length())?;
            if !copy.setData_forType(&data, &kind) {
                return None;
            }
        }
        snapshot.push(ProtocolObject::from_retained(copy));
    }
    Some(NSArray::from_retained_slice(&snapshot))
}

impl App {
    pub fn restore_clipboard(&mut self) {
        let Some(saved) = self.saved_clipboard.as_ref() else {
            return;
        };
        let pasteboard = NSPasteboard::generalPasteboard();
        if pasteboard.changeCount() == self.paste_generation {
            self.paste_generation =
                pasteboard.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
            if !saved.is_empty() && !pasteboard.writeObjects(saved) {
                crate::app::state::log("pasteboard: restoring saved items failed");
                return;
            }
        }
        self.saved_clipboard = None;
    }

    pub fn stage_clipboard(&mut self, after: &str) -> bool {
        if secure_input() {
            return false;
        }
        let pasteboard = NSPasteboard::generalPasteboard();
        let generation = pasteboard.changeCount();
        let reuse = self.saved_clipboard.is_some() && generation == self.paste_generation;
        if !reuse {
            self.saved_clipboard = None;
        }
        // Prepare every representation before taking ownership of the clipboard.
        let item = NSPasteboardItem::new();
        let empty = objc2_foundation::NSData::new();
        if !item.setString_forType(&ns_str(after), unsafe { NSPasteboardTypeString })
            || !item.setData_forType(&empty, &ns_str("org.nspasteboard.TransientType"))
            || !item.setData_forType(&empty, &ns_str("org.nspasteboard.AutoGeneratedType"))
        {
            return false;
        }
        let staged = NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)]);
        if !reuse {
            self.saved_clipboard = clipboard_snapshot(pasteboard.pasteboardItems());
        }
        if self.saved_clipboard.is_none() || generation != pasteboard.changeCount() || secure_input() {
            if !reuse {
                self.saved_clipboard = None;
            }
            return false;
        }
        // Keep our own generation, never adopt a concurrent user's copy.
        self.paste_generation =
            pasteboard.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        let written = pasteboard.writeObjects(&staged) && pasteboard.changeCount() == self.paste_generation;
        if !written {
            self.restore_clipboard();
        }
        written
    }

    fn replace_in_field(
        &mut self,
        proxy: CGEventTapProxy,
        focus: &Focus,
        before: &str,
        after: &str,
    ) -> SuffixEdit {
        let mut post_input = |source| {
            let pid = focus.pid();
            if secure_input() || frontmost_pid() != pid {
                return false;
            }
            let direct = if focus.exposes_text() {
                short_text_events(after, self.keyboard)
            } else {
                None
            };
            let Some((keys, clipboard)) =
                field_input(after, self.keyboard, direct, |text| self.stage_clipboard(text))
            else {
                return false;
            };
            // Snapshotting the clipboard can call another application. Recheck
            // the field and the exact selection immediately before delivery.
            let ready = Focus::capture(pid, None, crate::app::state::own_pid())
                .is_some_and(|now| focus.matches(&now) && now.selection_matches(source, before))
                && (!clipboard || NSPasteboard::generalPasteboard().changeCount() == self.paste_generation)
                && !secure_input()
                && frontmost_pid() == pid;
            if ready {
                post_from_tap(proxy, pid, &keys);
            }
            release_events(keys);
            if clipboard {
                if ready {
                    self.restore_clipboard_later();
                } else {
                    self.restore_clipboard();
                }
            }
            ready
        };
        focus.replace_suffix(before, after, Some(&mut post_input))
    }

    pub fn restore_clipboard_later(&mut self) {
        let ours = self.paste_generation;
        let block = block2::RcBlock::new(move |_: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            crate::app::state::log("timer: clipboard restore");
            with_app(|state| {
                if state.paste_generation == ours {
                    state.restore_clipboard();
                }
            });
        });
        unsafe {
            let _ =
                objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, false, &block);
        }
    }

    fn finish_terminal(&mut self, previous: Option<String>, replay: bool, allow_submit: bool) {
        if let Some(timer) = self.terminal_timer.take() {
            unsafe {
                let _: () = msg_send![&*timer, invalidate];
            }
        }
        let keys = std::mem::take(&mut self.terminal_keys);
        let pid = self.terminal_pid;
        let switched = previous.is_some() && previous != self.layouts.source_id() && frontmost_pid() == pid;
        // Replay to the terminal that received the physical keys, after the edit.
        // Avoid replaying regular input into whichever app gained focus meanwhile.
        for key in keys {
            let code = unsafe { CGEventGetIntegerValueField(key, K_CG_KEYBOARD_EVENT_KEYCODE) } as u16;
            if !replay || (!allow_submit && (code == KVK_RETURN || code == KVK_KEYPAD_ENTER)) {
                cf_release(key);
                continue;
            }
            let flags = unsafe { CGEventGetFlags(key) };
            let kind = unsafe { CGEventGetType(key) };
            if switched
                && kind == K_CG_EVENT_KEY_DOWN
                && flags & (COMMAND_FLAGS | K_CG_EVENT_FLAG_SECONDARY_FN) == 0
            {
                let keyboard =
                    unsafe { CGEventGetIntegerValueField(key, K_CG_KEYBOARD_EVENT_KEYBOARD_TYPE) } as u32;
                let keyboard = if keyboard != 0 { keyboard } else { self.keyboard };
                let c = self.layouts.character_for_key(code, flags, keyboard, false);
                if c != 0 {
                    unsafe { CGEventKeyboardSetUnicodeString(key, 1, &c) };
                }
            }
            unsafe {
                CGEventSetIntegerValueField(key, K_CG_EVENT_SOURCE_USER_DATA, REPLAY_TAG | pid as u32 as i64);
                if self.tap_proxy.is_null() {
                    CGEventPost(K_CG_SESSION_EVENT_TAP, key);
                } else {
                    // Inside the tap callback: deliver the held keys ahead of
                    // the event being handled, in the order they were typed.
                    CGEventSetIntegerValueField(key, K_CG_EVENT_SOURCE_USER_DATA, EVENT_TAG);
                    CGEventTapPostEvent(self.tap_proxy, key);
                }
                CFRelease(key);
            }
        }
    }

    pub fn replace_terminal(
        &mut self,
        before: &str,
        after: &str,
        bundle: Option<String>,
        focus: Focus,
        completion: AppliedEdit,
    ) -> bool {
        if self.terminal_job.is_some()
            || before.is_empty()
            || after.is_empty()
            || after.chars().count() > 513
            || after.chars().any(char::is_control)
        {
            return false;
        }
        let pid = focus.pid();
        let mut job = TerminalJob {
            edit: TerminalEdit::new(before.encode_utf16().collect(), after.encode_utf16().collect()),
            phase: TerminalPhase::FindSource,
            deadline: 0.0,
            had_caret_at_end: false,
            observed_motion: false,
            probe: 0,
            moved_at: 0.0,
            use_ax_value: false,
            menu_item: None,
            before: before.encode_utf16().collect(),
            after: after.encode_utf16().collect(),
            left: Vec::new(),
            right: Vec::new(),
            erase: Vec::new(),
            erase_inserted: Vec::new(),
            paste_keys: Vec::new(),
            probe_delete: Vec::new(),
            pid,
            focus,
            bundle,
            completion: Some(completion),
        };
        let keyboard = self.keyboard;
        if !add_key_pair(&mut job.probe_delete, KVK_DELETE, 0, 0, keyboard)
            || !add_key_pair(
                &mut job.paste_keys,
                KVK_ANSI_V,
                K_CG_EVENT_FLAG_COMMAND,
                0,
                keyboard,
            )
        {
            return false;
        }
        for _ in before.chars() {
            if !add_key_pair(&mut job.left, KVK_LEFT_ARROW, 0, 0, keyboard)
                || !add_key_pair(&mut job.right, KVK_RIGHT_ARROW, 0, 0, keyboard)
                || !add_key_pair(&mut job.erase, KVK_DELETE, 0, 0, keyboard)
            {
                return false;
            }
        }
        for _ in after.chars() {
            if !add_key_pair(&mut job.erase_inserted, KVK_DELETE, 0, 0, keyboard) {
                return false;
            }
        }
        self.terminal_pid = pid;
        let window = job.bundle.as_deref() == Some("org.tabby") && job.focus.window_only();
        job.deadline = monotonic() + source_wait(window);
        self.terminal_job = Some(job);
        let block = block2::RcBlock::new(move |_: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            with_app(App::terminal_step);
        });
        let timer = unsafe {
            objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.018, true, &block)
        };
        self.terminal_timer = Some(unsafe { Retained::cast_unchecked(timer) });
        true
    }

    fn commit_edit(&mut self, edit: AppliedEdit) {
        if let Some(first) = layout_character(&edit.changes)
            && !self.layouts.select_for_character(first)
        {
            crate::app::state::log("layout: unconfirmed after replacement");
        }
        self.recent = edit.recent;
        self.boundaries = edit.boundaries;
        if edit.delimiter {
            self.recent.push(b' ' as u16);
        }
        if edit.undo {
            self.last_line.clear();
            self.last_changes.clear();
        } else {
            self.last_line = self.recent.clone();
            self.last_changes = edit.changes;
        }
        self.word.clear();
        self.starting_source = None;
        self.starting_other = None;
    }

    fn plan_for(&mut self, line: &[u16], typing: bool, bundle: Option<&str>) -> PhrasePlan {
        let mut bounds = self.boundaries;
        bounds.truncate(line.len());
        let start = bounds.literal_end;
        let part = &line[start..];
        let text_app = bundle.is_some() && !manual_by_default(bundle);
        let prose = text_app && self.focus.as_ref().is_some_and(Focus::exposes_text);
        let changes = self.changes(part, manual_by_default(bundle));
        let lemma = |word: &[u16]| self.morphology.lemma(word);
        let guess = |word: &[u16]| {
            if !self.spelling_enabled || self.personal_words.contains(&macswitcher_core::text::lower(word)) {
                return Text::new();
            }
            spelling_suggestion(word, &self.words, &lemma)
        };
        let style = if prose {
            InputStyle::Prose {
                preceding: &line[..start],
                guess: &guess,
                lemma: &lemma,
            }
        } else if text_app && self.spelling_enabled {
            InputStyle::Spelling(&guess)
        } else {
            InputStyle::Literal
        };
        let mut plan =
            plan_input(part, changes, &self.glossary, &self.typos, style, typing).in_recent_text(bounds);
        if prose
            && self.spelling_enabled
            && part.iter().any(|&c| c > b' ' as u16)
            && let Some(map) = self.layouts.active_map()
        {
            macswitcher_core::candidates::Candidates {
                map,
                words: &self.words,
                tools: &self.tools,
                personal: &self.personal_words,
                known_form: &|word| self.morphology.known_form(word, &self.words),
            }
            .complete_with_profile(line, &mut plan, &guess, &self.language);
        }
        plan
    }

    pub fn append_recent(&mut self, c: u16) {
        let length = self.recent.len() + 1;
        macswitcher_core::phrase::append_recent(&mut self.recent, c);
        let removed = length.saturating_sub(self.recent.len());
        self.boundaries.remove_prefix(removed);
    }

    pub fn rewrite(&mut self, proxy: CGEventTapProxy, app_ptr: *mut AnyObject, automatic: bool) -> bool {
        if !self.word.can_flip() {
            crate::app::state::log("rewrite: cannot flip");
            return false;
        }
        let undo = self.word.flipped();
        let expected = if undo {
            self.starting_other.clone()
        } else {
            self.starting_source.clone()
        };
        let target = if undo {
            self.starting_source.clone()
        } else {
            self.starting_other.clone()
        };
        if (expected.is_some() || target.is_some())
            && (expected != self.layouts.source_id() || target != self.layouts.other_id())
        {
            crate::app::state::log("rewrite: layout changed");
            return false;
        }
        let pid = unsafe { msg_send![app_ptr, processIdentifier] };
        let bundle = bundle_id(app_ptr);
        let mut before = self.word.text(undo);
        if self.word.trailing_space() {
            before.push(' ' as u16);
        }
        let Ok(now) = Focus::checked_capture(pid, bundle.as_deref(), crate::app::state::own_pid()) else {
            self.reset();
            return false;
        };
        if let (Some(stored), Some(captured)) = (&self.focus, &now)
            && !stored.matches(captured)
        {
            crate::app::state::log("rewrite: focus changed");
            return false;
        }
        let source = text_string(&before);
        let verified = now
            .as_ref()
            .is_some_and(|focus| focus.can_replace(&source, automatic));
        if !allow_key_retype(bundle.as_deref()) {
            let Some(focus) = now
                .as_ref()
                .filter(|f| verified && f.exposes_text() && f.has_caret())
            else {
                return false;
            };
            let mut desired = self.word.text(!undo);
            if self.word.trailing_space() {
                desired.push(b' ' as u16);
            }
            match self.replace_in_field(proxy, focus, &text_string(&before), &text_string(&desired)) {
                SuffixEdit::InputPosted | SuffixEdit::Written => {
                    self.layouts.select_other();
                    self.finish_word_flip(&before, desired);
                    return true;
                }
                SuffixEdit::Unchanged => return false,
                _ => {
                    self.reset();
                    return true;
                }
            }
        }
        if !verified {
            return false;
        }
        let mut events: Vec<CGEventRef> = Vec::new();
        for _ in 0..before.len() {
            if !add_key_pair(&mut events, KVK_DELETE, 0, 0, self.keyboard) {
                release_events(events);
                return false;
            }
        }
        for key in self.word.keys() {
            if !add_key_pair(
                &mut events,
                key.code,
                key.flags,
                if undo { key.original } else { key.alternate },
                self.keyboard,
            ) {
                release_events(events);
                return false;
            }
        }
        if self.word.trailing_space() && !add_key_pair(&mut events, KVK_SPACE, 0, ' ' as u16, self.keyboard) {
            release_events(events);
            return false;
        }
        if !prepare_retype(
            &mut self.layouts,
            pid,
            |layouts| layouts.select_other(),
            || {
                now.as_ref()
                    .is_some_and(|focus| still_matches(focus, bundle.as_deref(), &source, automatic))
            },
        ) {
            release_events(events);
            return false;
        }
        for event in &events {
            unsafe { CGEventTapPostEvent(proxy, *event) };
        }
        release_events(events);
        let mut replacement = self.word.text(!undo);
        if self.word.trailing_space() {
            replacement.push(' ' as u16);
        }
        self.finish_word_flip(&before, replacement);
        true
    }

    fn finish_word_flip(&mut self, old: &[u16], replacement: Text) {
        if self.recent.len() >= old.len() && self.recent[self.recent.len() - old.len()..] == old[..] {
            let start = self.recent.len() - old.len();
            self.recent.splice(start..start + old.len(), replacement);
        } else {
            self.recent = replacement;
            self.boundaries = Default::default();
        }
        self.last_changes.clear();
        self.word.flip();
    }

    pub fn rewrite_line(
        &mut self,
        proxy: CGEventTapProxy,
        app_ptr: *mut AnyObject,
        automatic: bool,
        undo: bool,
    ) -> (bool, bool) {
        let mut reserved = false;
        let line = if undo {
            self.last_line.clone()
        } else {
            self.recent.clone()
        };
        let bundle = bundle_id(app_ptr);
        let terminal = is_terminal(bundle.as_deref());
        let mut plan = PhrasePlan::default();
        if automatic {
            plan = self.plan_for(&line, true, bundle.as_deref());
            reserved = !plan.terms.edits.is_empty() || plan.terms.pending != NPOS;
            if !reserved && plan.layout.is_empty() {
                return (false, reserved);
            }
        }
        let pid = unsafe { msg_send![app_ptr, processIdentifier] };
        let Ok(now) = Focus::checked_capture(pid, bundle.as_deref(), crate::app::state::own_pid()) else {
            self.reset();
            return (false, true);
        };
        if let (Some(stored), Some(captured)) = (&self.focus, &now)
            && !stored.matches(captured)
            && !(stored.window_only() && stored.same_window_proxy(captured) && captured.exposes_text())
        {
            crate::app::state::log("rewrite_line: focus changed");
            return (false, reserved);
        }
        if !automatic && !undo {
            plan = self.plan_for(&line, false, bundle.as_deref());
            reserved = !plan.terms.edits.is_empty();
        }
        let edits = if undo {
            inverse_changes(&self.last_changes)
        } else {
            combine_changes(plan.layout.clone(), &plan.terms)
        };
        if edits.is_empty() {
            crate::app::state::log("rewrite_line: no edits");
            return (false, reserved);
        }

        for edit in &edits {
            if edit.start + edit.from.len() > line.len()
                || line[edit.start..edit.start + edit.from.len()] != edit.from[..]
            {
                return (false, reserved);
            }
        }
        let first = edits[0].start;
        let changed = apply_changes(&line, &edits);
        let before = text_string(&line[first..]);
        let after = text_string(&changed[first..]);
        let has_literal = edits.iter().any(|edit| edit.kind != EditKind::Layout);
        let mut check_start = first;
        if has_literal {
            while check_start > 0 && line[check_start - 1] != ' ' as u16 {
                check_start -= 1;
            }
        }
        if frontmost_pid() != pid || secure_input() || now.is_none() {
            return (false, reserved);
        }
        let check = text_string(&line[check_start..]);
        let verified = now
            .as_ref()
            .is_some_and(|focus| focus.can_replace(&check, automatic));
        // Only the complete last word captured here, with the same target at
        // word start, delimiter and dispatch. Never retype a phrase blindly.
        let retype_word = automatic
            && !undo
            && !self.word.trailing_space()
            && !self.word.flipped()
            && can_retype_glossary_word(&line, &self.word.text(false), &edits)
            && now.as_ref().is_some_and(|current| {
                self.focus.as_ref().is_some_and(|stored| stored.matches(current))
                    && retype_target(bundle.as_deref(), current.has_caret(), verified)
            });
        // Only the asynchronous terminal path can verify the source later.
        if !verified && !terminal {
            return (false, reserved);
        }
        let (inserted, consume_space) = field_payload(after, automatic, terminal);
        let field = if verified && !retype_word {
            let focus = now.as_ref().expect("verified focus");
            if terminal && has_literal {
                // A writable terminal text control can replace a verified suffix directly.
                focus.replace_suffix(&before, &inserted, None)
            } else if terminal {
                SuffixEdit::Unchanged
            } else {
                self.replace_in_field(proxy, focus, &before, &inserted)
            }
        } else {
            SuffixEdit::Unchanged
        };
        if !allow_key_retype(bundle.as_deref()) {
            crate::app::state::log(&format!(
                "rewrite_line: Hermes verified={verified} result={field:?}"
            ));
            if field == SuffixEdit::Unchanged {
                return (false, true);
            }
        }
        if field == SuffixEdit::Accepted {
            // The host may still be publishing the write. Do not retry it.
            let first = layout_character(&edits);
            self.reset();
            if let Some(first) = first
                && !self.layouts.select_for_character(first)
            {
                crate::app::state::log("layout: unconfirmed after accepted write");
            }
            if automatic {
                self.swallow_key_up = KVK_SPACE as i32;
            }
            return (true, reserved);
        }
        if field == SuffixEdit::Unconfirmed {
            self.reset();
            if automatic {
                self.swallow_key_up = KVK_SPACE as i32;
            }
            return (true, reserved);
        }
        // As with a physical retype, track the expected text for queued input.
        // Subsequent field edits (including undo) verify their source again.
        let direct = matches!(field, SuffixEdit::Written | SuffixEdit::InputPosted);
        // A key-by-key retype outside the terminal still uses physical Space.
        let include_space = consume_space && (direct || terminal);
        let mut bounds = self.boundaries;
        bounds.truncate(line.len());
        let completion = AppliedEdit {
            recent: changed,
            boundaries: bounds.after_edits(&edits, undo),
            changes: edits.clone(),
            undo,
            delimiter: automatic,
        };
        if !direct {
            let russian = |c: u16| (0x410..=0x44f).contains(&c) || c == 0x451;
            let target_ru = edits
                .last()
                .and_then(|edit| edit.to.first())
                .is_some_and(|&c| russian(c));
            let mixed = edits
                .iter()
                .any(|edit| edit.to.first().is_some_and(|&c| russian(c) != target_ru));
            if terminal && (!verified || has_literal || mixed) && !retype_word {
                let Some(fresh) = now else {
                    return (false, reserved);
                };
                let source = if include_space {
                    format!("{before} ")
                } else {
                    before
                };
                let queued = self.replace_terminal(&source, &inserted, bundle, fresh, completion);
                return (queued, reserved);
            } else {
                if has_literal && !retype_word {
                    return (false, reserved);
                }
                let mut events: Vec<CGEventRef> = Vec::new();
                let mut cursor = line.len();
                for edit in edits.iter().rev() {
                    let end = edit.start + edit.from.len();
                    while cursor > end {
                        if !add_key_pair(&mut events, KVK_LEFT_ARROW, 0, 0, self.keyboard) {
                            release_events(events);
                            return (false, reserved);
                        }
                        cursor -= 1;
                    }
                    for _ in 0..edit.from.len() {
                        if !add_key_pair(&mut events, KVK_DELETE, 0, 0, self.keyboard) {
                            release_events(events);
                            return (false, reserved);
                        }
                    }
                    for &c in &edit.to {
                        let key = self.layouts.key_for_character(c, self.keyboard);
                        if key.original == 0
                            || !add_key_pair(&mut events, key.code, key.flags, c, self.keyboard)
                        {
                            release_events(events);
                            return (false, reserved);
                        }
                    }
                }
                while cursor < line.len() {
                    if !add_key_pair(&mut events, KVK_RIGHT_ARROW, 0, 0, self.keyboard) {
                        release_events(events);
                        return (false, reserved);
                    }
                    cursor += 1;
                }
                // Post the delimiter in the same batch, after switching the input
                // source. Passing through the original event can lose the space
                // while the terminal is processing the layout change.
                if include_space && !add_key_pair(&mut events, KVK_SPACE, 0, b' ' as u16, self.keyboard) {
                    release_events(events);
                    return (false, reserved);
                }
                if !prepare_retype(
                    &mut self.layouts,
                    pid,
                    |layouts| {
                        // A user switch to the desired language is not ours to roll back.
                        let previous = layouts.source_id();
                        layouts.refresh();
                        select_retype_source(previous.as_deref(), layouts.source_id().as_deref(), || {
                            edits
                                .last()
                                .and_then(|edit| edit.to.first())
                                .is_some_and(|&c| layouts.select_for_character_from_cache(c))
                        })
                    },
                    || {
                        now.as_ref()
                            .is_some_and(|focus| still_matches(focus, bundle.as_deref(), &check, automatic))
                    },
                ) {
                    crate::app::state::log("rewrite_line: delivery cancelled");
                    release_events(events);
                    return (false, reserved);
                }
                if retype_word {
                    post_from_tap(proxy, pid, &events);
                    crate::app::state::log("rewrite_line: glossary word posted");
                } else if terminal {
                    post_keys(&events, pid);
                } else {
                    for event in &events {
                        unsafe { CGEventTapPostEvent(proxy, *event) };
                    }
                }
                release_events(events);
            }
        }
        if include_space {
            self.swallow_key_up = KVK_SPACE as i32;
        }
        self.commit_edit(completion);
        self.focus = now;
        (true, reserved)
    }

    pub fn terminal_step(&mut self) {
        let Some(mut job) = self.terminal_job.take() else {
            return;
        };
        let focused = job.focused();
        let expired = monotonic() >= job.deadline;
        if !focused && !expired && job.focus_unknown() {
            // Ask again on the next tick instead of abandoning a half-made edit.
            self.terminal_job = Some(job);
            return;
        }
        let snapshot = if focused && (!expired || job.phase != TerminalPhase::FindSource) {
            job.screen()
        } else {
            None
        };
        if let Some((screen, caret)) = &snapshot {
            let confirmed =
                job.phase == TerminalPhase::ConfirmErase && job.edit.replacement_visible(screen, *caret);
            if confirmed && job.focused() {
                self.terminal_warning = false;
                self.restore_clipboard_later();
                let previous = self.layouts.source_id();
                if let Some(completion) = job.completion.take() {
                    self.commit_edit(completion);
                }
                self.finish_terminal(previous, true, true);
                return;
            }
            if job.phase == TerminalPhase::ConfirmRestore
                && job.edit.original_restored(screen, *caret)
                && job.focused()
            {
                self.terminal_warning = false;
                self.restore_clipboard_later();
                self.finish_terminal(None, true, false);
                self.reset();
                return;
            }
        }
        if focused && !expired && monotonic() < job.deadline {
            if let Some((screen, caret)) = &snapshot
                && !self.advance_terminal(&mut job, screen, *caret)
            {
                self.abort_terminal(job, true, snapshot);
                return;
            }
            self.terminal_job = Some(job);
            return;
        }
        if expired
            && focused
            && job.phase == TerminalPhase::FindSource
            && job.bundle.as_deref() == Some("org.tabby")
        {
            // Tabby's focused textarea may expose only its keyboard proxy.
            // Try the terminal area in the same window before abandoning the edit.
            let (before, after) = (&job.before, &job.after);
            let candidate = job.focus.terminal_window_value(|screen, caret| {
                let mut edit = TerminalEdit::new(before.clone(), after.clone());
                caret != NPOS && edit.locate(screen, caret) && caret == edit.start() + before.len()
            });
            if let Some((screen, caret)) = candidate {
                job.use_ax_value = true;
                if self.advance_terminal(&mut job, &screen, caret) {
                    self.terminal_job = Some(job);
                    return;
                }
            }
        }
        self.abort_terminal(job, true, snapshot);
    }

    // A true result keeps the job alive until the next snapshot or deadline.
    fn advance_terminal(&mut self, job: &mut TerminalJob, screen: &[u16], caret: usize) -> bool {
        match job.phase {
            TerminalPhase::FindSource => {
                let mut caret = caret;
                if !job.edit.locate(screen, caret) {
                    let Some((value, value_caret)) = job.focus.terminal_value_with_caret() else {
                        return true;
                    };
                    if !job.edit.locate(&text16(&value), value_caret) {
                        return true;
                    }
                    job.use_ax_value = true;
                    caret = value_caret;
                }
                if !job.focused() || !self.stage_clipboard(&text_string(&job.after)) {
                    return false;
                }
                job.menu_item = job.focus.paste_menu_item();
                if !job.focused() {
                    self.restore_clipboard();
                    return false;
                }
                job.had_caret_at_end = caret == job.edit.start() + job.before.len();
                post_keys(&job.left, job.pid);
                job.moved_at = monotonic();
                job.advance(TerminalPhase::Paste);
            }
            TerminalPhase::Paste => {
                if NSPasteboard::generalPasteboard().changeCount() != self.paste_generation {
                    return false;
                }
                if !job.edit.original_visible(screen) {
                    return true;
                }
                job.observed_motion = job.had_caret_at_end && caret == job.edit.start();
                if !job.observed_motion && (job.had_caret_at_end || monotonic() - job.moved_at < 0.06) {
                    return true;
                }
                if !job.focused() || NSPasteboard::generalPasteboard().changeCount() != self.paste_generation
                {
                    return false;
                }
                let menu_accepted = job.menu_item.is_some_and(|item| {
                    let result = unsafe { AXUIElementPerformAction(item, consts().press) };
                    result == K_AX_ERROR_SUCCESS || result == K_AX_ERROR_CANNOT_COMPLETE
                });
                if !menu_accepted {
                    post_keys(&job.paste_keys, job.pid);
                }
                job.advance(TerminalPhase::Verify);
            }
            TerminalPhase::Verify => {
                if !job.edit.paste_visible(screen)
                    || (job.observed_motion && caret != job.edit.start() + job.after.len())
                {
                    return true;
                }
                if !job.focused() {
                    return false;
                }
                if job.observed_motion {
                    post_keys(&job.right, job.pid);
                } else {
                    // In a screen-only terminal the probe proves where Right landed.
                    let (code, character) = if job.edit.probe_visible(screen, b'1' as u16) {
                        (KVK_ANSI_2, b'2' as u16)
                    } else {
                        (KVK_ANSI_1, b'1' as u16)
                    };
                    let mut probe_keys = Vec::new();
                    let ready = add_key_pair(&mut probe_keys, code, 0, character, self.keyboard);
                    if ready {
                        job.probe = character;
                        post_keys(&job.right, job.pid);
                        post_keys(&probe_keys, job.pid);
                    }
                    release_events(probe_keys);
                    if !ready {
                        return false;
                    }
                }
                job.advance(TerminalPhase::EraseOriginal);
            }
            TerminalPhase::EraseOriginal => {
                if !job.edit.paste_visible(screen)
                    || (job.observed_motion && caret != job.edit.start() + job.after.len() + job.before.len())
                    || (!job.observed_motion && !job.edit.probe_visible(screen, job.probe))
                {
                    return true;
                }
                if !job.focused() {
                    return false;
                }
                if !job.observed_motion {
                    post_keys(&job.probe_delete, job.pid);
                }
                post_keys(&job.erase, job.pid);
                job.advance(TerminalPhase::ConfirmErase);
            }
            TerminalPhase::ConfirmErase | TerminalPhase::ConfirmRestore => {}
        }
        true
    }

    pub fn cancel_terminal(&mut self) {
        let Some(mut job) = self.terminal_job.take() else {
            return;
        };
        let snapshot = if job.phase != TerminalPhase::FindSource && job.focused() {
            job.screen()
        } else {
            None
        };
        self.abort_terminal(job, false, snapshot);
    }

    fn abort_terminal(&mut self, mut job: TerminalJob, timer_failure: bool, snapshot: Option<(Text, usize)>) {
        let focused = job.focused();
        crate::app::state::log(&format!(
            "terminal: abort phase={:?} timer={timer_failure} focused={focused}",
            job.phase
        ));
        let untouched = job.phase == TerminalPhase::FindSource;
        let confirmed = job.phase == TerminalPhase::ConfirmErase
            && snapshot
                .as_ref()
                .is_some_and(|(screen, caret)| job.edit.replacement_visible(screen, *caret));
        if !untouched {
            // A cancellation from a click or navigation key can change the caret
            // before synthetic events arrive. Only a timer failure can retry.
            if timer_failure
                && focused
                && snapshot
                    .as_ref()
                    .is_some_and(|(screen, caret)| job.restore_line(screen, *caret))
            {
                job.advance(TerminalPhase::ConfirmRestore);
                self.terminal_job = Some(job);
                return;
            }
            self.terminal_warning = !confirmed;
            if job.phase == TerminalPhase::Paste {
                self.restore_clipboard();
            } else {
                self.restore_clipboard_later();
            }
        }
        if timer_failure && untouched && focused && job.completion.as_ref().is_some_and(|edit| edit.delimiter)
        {
            self.append_recent(b' ' as u16);
            self.word.space();
        }
        self.finish_terminal(None, focused, timer_failure && untouched);
        if timer_failure && (!untouched || !focused) {
            self.reset();
        }
    }
}

pub fn bundle_id(app_ptr: *mut AnyObject) -> Option<String> {
    unsafe {
        let value: *mut objc2_foundation::NSString = msg_send![app_ptr, bundleIdentifier];
        if value.is_null() {
            None
        } else {
            Some((*value).to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_retype_rejects_external_switch_to_target_before_selection() {
        let previous = Some("ABC");
        let refreshed = Some("Russian-PC");
        // The requested language is already active, so selection would succeed
        // without switching and a failed focus check would undo the user's choice.
        assert!(!select_retype_source(previous, refreshed, || true));
        assert!(select_retype_source(previous, previous, || true));
    }

    #[test]
    fn cancelled_retype_restores_only_its_own_layout_switch() {
        let previous = Some("ABC");
        let target = Some("Russian-PC");
        let restore = |matched, active, other, pid, secure| {
            rollback_retype(matched, previous, target, (active, other), 42, pid, secure)
        };
        assert!(restore(false, target, previous, 42, false));
        assert!(!restore(true, target, previous, 42, false));
        assert!(!restore(false, Some("Russian"), previous, 42, false));
        assert!(!restore(false, previous, target, 42, false));
        assert!(!restore(false, None, previous, 42, false));
        assert!(!restore(false, target, Some("US"), 42, false));
        assert!(!restore(false, target, previous, 43, false));
        assert!(!restore(false, target, previous, 42, true));
        assert!(!rollback_retype(
            false,
            previous,
            previous,
            (previous, previous),
            42,
            42,
            false
        ));
    }

    #[test]
    fn private_pasteboard_round_trip_preserves_ownership() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let kind = unsafe { NSPasteboardTypeString };
        assert!(board.setString_forType(&ns_str("original"), kind));
        let saved = clipboard_snapshot(board.pasteboardItems()).unwrap();
        let generation = board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        let item = NSPasteboardItem::new();
        assert!(item.setString_forType(&ns_str("temporary"), kind));
        let staged = NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)]);
        assert!(board.writeObjects(&staged));
        assert_eq!(generation, board.changeCount());
        board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
        assert!(board.writeObjects(&saved));
        assert_eq!(board.stringForType(kind).unwrap().to_string(), "original");
        board.clearContents();
    }

    #[test]
    fn clipboard_snapshot_distinguishes_failure_from_empty() {
        assert!(clipboard_snapshot(None).is_none());
        assert!(clipboard_snapshot(Some(NSArray::new())).unwrap().is_empty());
        let entry = NSPasteboardItem::new();
        assert!(entry.setString_forType(&ns_str("fixture"), unsafe { NSPasteboardTypeString }));
        let items = NSArray::from_retained_slice(std::slice::from_ref(&entry));
        assert_eq!(clipboard_snapshot(Some(items.clone())).unwrap().len(), 1);
        assert!(entry.setString_forType(&ns_str(""), &ns_str("org.nspasteboard.ConcealedType")));
        assert!(clipboard_snapshot(Some(items)).is_none());
    }

    #[test]
    fn automatic_field_payload_follows_delivery() {
        for word in ["согласен", "согласен!", "!?", "abcdefghijklmnopqrst"] {
            assert_eq!(field_payload(word.into(), true, false), (word.into(), false));
            assert_eq!(field_payload(word.into(), true, true), (format!("{word} "), true));
        }
        for terminal in [true, false] {
            for text in ["два слова", "abcdefghijklmnopqrstu"] {
                assert_eq!(
                    field_payload(text.into(), true, terminal),
                    (format!("{text} "), true)
                );
                assert_eq!(field_payload(text.into(), false, terminal), (text.into(), false));
            }
            assert_eq!(
                field_payload("слово! ".into(), false, terminal),
                ("слово! ".into(), false)
            );
        }
    }

    #[test]
    fn automatic_unicode_event_failure_never_stages_a_bare_paste() {
        for text in ["?!", "привет", "два слова"] {
            let (payload, consumed) = field_payload(text.into(), true, false);
            let mut staged = None;
            let input = field_input(&payload, 0, None, |value| {
                staged = Some(value.to_owned());
                false
            });
            assert!(input.is_none());
            assert_eq!(staged, consumed.then(|| format!("{text} ")));
        }
    }

    #[test]
    fn hermes_requires_verified_replacement_without_backspaces() {
        let host = Some("com.nousresearch.hermes");
        assert!(!allow_key_retype(host));
        assert!(allow_key_retype(Some("org.tabby")));
    }

    #[test]
    fn unavailable_terminal_does_not_hold_the_next_word() {
        assert!(source_wait(true) < 0.1);
        assert_eq!(source_wait(false), 0.35);
    }

    #[test]
    fn a_window_or_caret_alone_never_authorizes_deletion() {
        assert!(!retype_target(Some("org.tabby"), false, true));
        assert!(!retype_target(Some("org.tabby"), true, false));
        assert!(!retype_target(Some("com.google.Chrome"), false, true));
        assert!(retype_target(Some("org.tabby"), true, true));
        assert!(!retype_target(None, true, true));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventKeyboardGetUnicodeString(
            event: CGEventRef,
            capacity: usize,
            length: *mut usize,
            text: *mut u16,
        );
    }

    #[test]
    fn short_replacements_use_one_unicode_key_down_without_paste() {
        for word in [
            "!",
            "?",
            ".",
            ",",
            ":",
            ";",
            "…",
            "...",
            "?!",
            "!!!",
            "push ",
            "привет ",
            "Push",
            "ё",
            "abcdefghijklmnopqrs ",
            "согласен! ",
            "пусть ",
        ] {
            let events = short_text_events(word, 0).unwrap_or_else(|| panic!("unexpected paste: {word:?}"));
            assert_eq!(events.len(), 2);
            unsafe {
                assert_eq!(CGEventGetType(events[0]), K_CG_EVENT_KEY_DOWN);
                assert_eq!(CGEventGetType(events[1]), K_CG_EVENT_KEY_UP);
                let mut text = [0u16; 20];
                let mut length = 0;
                CGEventKeyboardGetUnicodeString(events[0], text.len(), &mut length, text.as_mut_ptr());
                assert_eq!(String::from_utf16(&text[..length]).unwrap(), word);
                for &event in &events {
                    assert_eq!(
                        CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA),
                        EVENT_TAG
                    );
                }
            }
            release_events(events);
        }
        for word in [
            "",
            " ",
            "! ",
            "a!b ",
            "two words ",
            "push  ",
            "abcdefghijklmnopqrst ",
            "push\n",
        ] {
            assert!(short_text_events(word, 0).is_none());
        }
    }
}
