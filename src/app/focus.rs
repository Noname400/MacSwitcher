//! Accessibility access to the focused element: text around the caret,
//! selected phrases, the paste menu item and in-place replacement.

use crate::app::platform::*;
use objc2::rc::Retained;
use objc2_foundation::NSString;

const TERMINALS: &[&str] = &[
    "com.apple.terminal",
    "com.googlecode.iterm2",
    "com.mitchellh.ghostty",
    "net.kovidgoyal.kitty",
    "org.alacritty",
    "org.alacritty.alacritty",
    "com.github.wez.wezterm",
    "dev.warp.warp-stable",
    "dev.warp.warp",
    "co.zeit.hyper",
    "org.tabby",
    "com.termius-dmg.mac",
];

const MANUAL_PREFIXES: &[&str] = &[
    "com.jetbrains.",
    "com.microsoft.vscode",
    "com.vscodium.",
    "com.apple.dt.xcode",
    "com.todesktop.230313mzl4w4u92",
    "com.exafunction.windsurf",
    "com.sublimetext.",
    "dev.zed.",
    "org.gnu.emacs",
    "org.vim.",
    "com.qvacua.vimr",
    "com.google.android.studio",
    "com.visualstudio.code",
    "com.google.antigravity",
];

pub fn is_terminal(bundle: Option<&str>) -> bool {
    let Some(bundle) = bundle else {
        return false;
    };
    let name = bundle.to_lowercase();
    TERMINALS.contains(&name.as_str())
}

pub fn manual_by_default(bundle: Option<&str>) -> bool {
    let Some(bundle) = bundle else {
        return true;
    };
    if is_terminal(Some(bundle)) {
        return true;
    }
    let name = bundle.to_lowercase();
    MANUAL_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuffixEdit {
    Unchanged,
    Written,
    InputPosted,
    /// The host accepted the write but has not published the new text yet.
    Accepted,
    Unconfirmed,
}

pub struct Focus {
    hermes: bool,
    pid: i32,
    element: AXUIElementRef,
    window_only: bool,
    text_role: bool,
    terminal_area: Option<AXUIElementRef>,
}

impl Drop for Focus {
    fn drop(&mut self) {
        cf_release(self.element);
        if let Some(area) = self.terminal_area {
            cf_release(area);
        }
    }
}

fn attr_value(element: AXUIElementRef, attribute: CFStringRef) -> Option<CFTypeRef> {
    ax_attribute(element, attribute)
}

fn attr_string(element: AXUIElementRef, attribute: CFStringRef) -> Option<Retained<NSString>> {
    let value = attr_value(element, attribute)?;
    // SAFETY: ownership transferred from the copy call; release on drop.
    let object = unsafe { Retained::from_raw(value as *mut objc2::runtime::AnyObject) }?;
    object.downcast::<NSString>().ok()
}

fn attr_bool(element: AXUIElementRef, attribute: CFStringRef) -> bool {
    let Some(value) = attr_value(element, attribute) else {
        return false;
    };
    let result = unsafe {
        let number = &*(value as *const objc2::runtime::AnyObject);
        objc2::msg_send![number, boolValue]
    };
    cf_release(value);
    result
}

fn attr_range(element: AXUIElementRef, attribute: CFStringRef) -> Option<CFRange> {
    let value = attr_value(element, attribute)?;
    let range = ax_range(value);
    cf_release(value);
    range
}

/// Owned copy of a CF value taken out of a CFArray.
fn retained(value: CFTypeRef) -> CFTypeRef {
    cf_retain(value)
}

fn children(element: AXUIElementRef, attribute: CFStringRef) -> Vec<CFTypeRef> {
    let Some(value) = attr_value(element, attribute) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    // SAFETY: the attribute is a CFArray of AX elements for the menu queries.
    unsafe {
        if CFGetTypeID(value) != CFArrayGetTypeID() {
            cf_release(value);
            return result;
        }
        let count = CFArrayGetCount(value);
        for index in 0..count {
            result.push(retained(CFArrayGetValueAtIndex(value, index)));
        }
    }
    cf_release(value);
    result
}

fn read_suffix(mut check: impl FnMut() -> bool, retry: bool) -> bool {
    let start = std::time::Instant::now();
    if check() {
        return true;
    }
    if !retry || start.elapsed().as_millis() >= 5 {
        return false;
    }
    // Allow the previous key to reach the host. Never retry a write.
    std::thread::sleep(std::time::Duration::from_millis(2));
    check()
}

// Some hosts publish their focused control only after an accessibility client
// queries the application role. Read it on a missing focus, not on every key.
fn resolve_focus<T>(
    pid: i32,
    mut read: impl FnMut() -> Result<T, i32>,
    read_role: impl FnOnce() -> bool,
    manual_request: impl FnOnce(),
) -> Option<T> {
    let error = match read() {
        Ok(element) => return Some(element),
        Err(error @ (K_AX_ERROR_NO_VALUE | K_AX_ERROR_ATTRIBUTE_UNSUPPORTED)) => error,
        Err(_) => return None,
    };
    thread_local! {
        static REQUEST: std::cell::Cell<(i32, f64)> = const { std::cell::Cell::new((0, 0.0)) };
    }
    REQUEST.with(|request| {
        let (last, time) = request.get();
        let now = crate::app::state::monotonic();
        if last == pid && now - time <= 30.0 {
            return None;
        }
        request.set((pid, now));
        if error == K_AX_ERROR_NO_VALUE && read_role() {
            match read() {
                Ok(element) => return Some(element),
                Err(K_AX_ERROR_NO_VALUE) => (),
                Err(_) => return None,
            }
        }
        // Publication can be asynchronous. The next normal capture still
        // reads focus, even during the cooldown. Never wait inside the tap.
        manual_request();
        None
    })
}

pub struct ProtectedInput;

impl Focus {
    pub fn capture(pid: i32, bundle: Option<&str>, own_pid: i32) -> Option<Focus> {
        Self::checked_capture(pid, bundle, own_pid).ok().flatten()
    }

    /// Only an unavailable AX tree may be retried. Protected input cancels the word.
    pub fn checked_capture(
        pid: i32,
        bundle: Option<&str>,
        own_pid: i32,
    ) -> Result<Option<Focus>, ProtectedInput> {
        if pid == own_pid || crate::app::state::secure_input() {
            return Err(ProtectedInput);
        }
        // SAFETY: creating an accessibility object for a running process.
        let application = unsafe { AXUIElementCreateApplication(pid) };
        if application.is_null() {
            return Ok(None);
        }
        unsafe { AXUIElementSetMessagingTimeout(application, 0.035) };
        let chromium = matches!(bundle, Some("org.tabby" | "com.google.Chrome"));
        let read = || {
            let mut value: CFTypeRef = std::ptr::null();
            // SAFETY: valid application element and out pointer.
            let error = unsafe { AXUIElementCopyAttributeValue(application, consts().focus_ui, &mut value) };
            if error == K_AX_ERROR_SUCCESS && !value.is_null() {
                Ok(value)
            } else {
                Err(error)
            }
        };
        let mut element = resolve_focus(
            pid,
            read,
            || attr_string(application, consts().role).is_some(),
            || {
                if chromium {
                    super::request_tree(application);
                    crate::app::state::log("focus: requested accessibility tree");
                }
            },
        );
        let window_only = element.is_none();
        if window_only && (is_terminal(bundle) || chromium) {
            element = attr_value(application, consts().focus_window);
        }
        cf_release(application);
        let Some(element) = element else { return Ok(None) };

        unsafe { AXUIElementSetMessagingTimeout(element, 0.035) };
        let role = attr_string(element, consts().role);
        let secure = attr_string(element, consts().subrole).is_some_and(|subrole| unsafe {
            CFEqual(&*subrole as *const NSString as CFTypeRef, consts().secure_field)
        });
        if role.is_none() || secure {
            cf_release(element);
            return if secure { Err(ProtectedInput) } else { Ok(None) };
        }
        let role = role.unwrap().to_string();
        let text_role = matches!(
            role.as_str(),
            "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField"
        );
        Ok(Some(Focus {
            hermes: bundle == Some("com.nousresearch.hermes"),
            pid,
            element,
            window_only,
            text_role,
            terminal_area: None,
        }))
    }

    pub fn debug_dump(&self) -> String {
        let role = attr_string(self.element, consts().role)
            .map(|value| value.to_string())
            .unwrap_or_default();
        let subrole = attr_string(self.element, consts().subrole)
            .map(|value| value.to_string())
            .unwrap_or_default();
        format!(
            "role={role} subrole={subrole} window_only={} text_role={} caret={}",
            self.window_only,
            self.text_role,
            self.has_caret()
        )
    }

    /// Whether the focused element exposes a text control.
    pub fn exposes_text(&self) -> bool {
        self.text_role && std::env::var_os("MACSWITCHER_FORCE_BLIND").is_none()
    }

    pub fn pid(&self) -> i32 {
        self.pid
    }

    pub fn has_caret(&self) -> bool {
        !self.window_only
            && attr_range(self.element, consts().selected_range)
                .is_some_and(|range| range.location >= 0 && range.length == 0)
    }

    pub fn window_only(&self) -> bool {
        self.window_only
    }

    // Only a window and its own child, never two different fields.
    pub fn same_window_proxy(&self, other: &Focus) -> bool {
        if self.pid != other.pid || self.window_only == other.window_only {
            return false;
        }
        let (window, field) = if self.window_only {
            (self, other)
        } else {
            (other, self)
        };
        let key = ns_str("AXWindow");
        let Some(parent) = attr_value(field.element, Retained::as_ptr(&key).cast()) else {
            return false;
        };
        let same = unsafe { CFEqual(parent, window.element) };
        cf_release(parent);
        same
    }

    pub fn matches(&self, other: &Focus) -> bool {
        self.pid == other.pid
            && self.window_only == other.window_only
            && unsafe { CFEqual(self.element, other.element) }
    }

    fn area(&mut self) -> Option<AXUIElementRef> {
        if !self.text_role && self.terminal_area.is_none() {
            let mut found = Vec::new();
            let mut remaining = 48usize;
            find_terminal_areas(self.element, &mut found, &mut remaining, 2);
            if found.len() != 1 || remaining == 0 {
                for area in found {
                    cf_release(area);
                }
                return None;
            }
            self.terminal_area = Some(found[0]);
        }
        Some(self.terminal_area.unwrap_or(self.element))
    }

    pub fn terminal_screen_with_caret(&mut self) -> Option<(Retained<NSString>, usize)> {
        let reference = self.area()?;
        let mut caret = usize::MAX;
        if let Some(selection) = attr_range(reference, consts().selected_range) {
            if selection.length != 0 {
                return None;
            }
            caret = selection.location as usize;
        }
        if let Some(range) = attr_range(reference, consts().visible_range)
            && range.length > 0
            && range.length <= 32768
            && let Some(screen) = ax_characters(reference, range)
            && screen.length() > 0
        {
            let location = range.location as usize;
            caret = if caret >= location && caret - location <= screen.length() {
                caret - location
            } else {
                usize::MAX
            };
            return Some((screen, caret));
        }
        terminal_value(reference, caret)
    }

    pub fn terminal_value_with_caret(&mut self) -> Option<(Retained<NSString>, usize)> {
        let reference = self.area()?;
        let caret = match attr_range(reference, consts().selected_range) {
            Some(selection) if selection.length != 0 => return None,
            Some(selection) => selection.location as usize,
            None => usize::MAX,
        };
        terminal_value(reference, caret)
    }

    pub fn terminal_window_value(
        &mut self,
        mut accepts: impl FnMut(&[u16], usize) -> bool,
    ) -> Option<(Vec<u16>, usize)> {
        let application = unsafe { AXUIElementCreateApplication(self.pid) };
        if application.is_null() {
            return None;
        }
        unsafe { AXUIElementSetMessagingTimeout(application, 0.035) };
        let window = attr_value(application, consts().focus_window);
        cf_release(application);
        let window = window?;
        let mut areas = Vec::new();
        let mut remaining = 48;
        find_terminal_areas(window, &mut areas, &mut remaining, 8);
        cf_release(window);

        let mut candidate = None;
        let mut ambiguous = remaining == 0 || areas.len() == 8;
        for area in areas {
            if !ambiguous && !unsafe { CFEqual(area, self.element) } {
                let snapshot = attr_range(area, consts().selected_range)
                    .filter(|range| range.length == 0 && range.location >= 0)
                    .and_then(|range| terminal_value(area, range.location as usize))
                    .map(|(value, caret)| (crate::app::platform::text(&value), caret));
                if let Some((value, caret)) = snapshot
                    && accepts(&value, caret)
                {
                    if candidate.is_none() {
                        candidate = Some((area, value, caret));
                        continue;
                    }
                    ambiguous = true;
                }
            }
            cf_release(area);
        }
        let (area, value, caret) = candidate?;
        if ambiguous {
            cf_release(area);
            return None;
        }
        if let Some(old) = self.terminal_area.replace(area) {
            cf_release(old);
        }
        Some((value, caret))
    }

    pub fn paste_menu_item(&self) -> Option<CFTypeRef> {
        // SAFETY: creating an accessibility object for a running process.
        let application = unsafe { AXUIElementCreateApplication(self.pid) };
        if application.is_null() {
            return None;
        }
        unsafe { AXUIElementSetMessagingTimeout(application, 0.05) };
        let bar = attr_value(application, consts().menu_bar);
        cf_release(application);
        let bar = bar?;
        let mut result = None;
        for top in children(bar, consts().children) {
            let title = attr_string(top, consts().title);
            let identifier = attr_string(top, consts().identifier);
            let named = title.as_ref().is_some_and(|title| {
                matches!(title.to_string().as_str(), "Edit" | "Правка" | "Редактирование")
            }) || identifier
                .as_ref()
                .is_some_and(|value| value.to_string() == "editMenu");
            if !named || result.is_some() {
                cf_release(top);
                continue;
            }
            for menu in children(top, consts().children) {
                for entry in children(menu, consts().children) {
                    let name = attr_string(entry, consts().title);
                    let identifier = attr_string(entry, consts().identifier);
                    let paste = name
                        .as_ref()
                        .is_some_and(|name| matches!(name.to_string().as_str(), "Paste" | "Вставить"))
                        || identifier
                            .as_ref()
                            .is_some_and(|value| value.to_string() == "paste:");
                    if result.is_none() && paste && attr_bool(entry, consts().enabled) {
                        result = Some(entry);
                        continue;
                    }
                    cf_release(entry);
                }
                cf_release(menu);
            }
            cf_release(top);
        }
        cf_release(bar);
        result
    }

    pub fn replace_suffix(
        &self,
        suffix: &str,
        replacement: &str,
        post_input: Option<&mut dyn FnMut(CFRange) -> bool>,
    ) -> SuffixEdit {
        if unsafe { IsSecureEventInputEnabled() } {
            return SuffixEdit::Unchanged;
        }
        replace_field_suffix(self, suffix, replacement, post_input)
    }

    pub fn selection_matches(&self, source: CFRange, text: &str) -> bool {
        self.selection() == Some(source) && self.selected_matches(source, text)
    }

    pub fn can_replace(&self, suffix: &str, automatic: bool) -> bool {
        if !self.exposes_text() || suffix.is_empty() {
            return false;
        }
        read_suffix(
            || self.suffix_matches(suffix, automatic),
            automatic && self.text_role,
        )
    }

    fn suffix_matches(&self, suffix: &str, automatic: bool) -> bool {
        let Some(range) = attr_range(self.element, consts().selected_range) else {
            return false;
        };
        let suffix_length = suffix.encode_utf16().count() as isize;
        if range.length != 0 || range.location < suffix_length {
            crate::app::state::log("can_replace: selection or caret too close to start");
            return false;
        }
        let mut start = range.location - suffix_length;
        // Inspect at most the typed word, its space and one preceding character.
        let check_boundary = automatic && start > 0;
        if check_boundary {
            start -= 1;
        }
        let requested = CFRange::make(start, range.location - start);
        let Some(text) = ax_characters(self.element, requested) else {
            return false;
        };
        let mut actual = text.to_string();
        if check_boundary {
            if actual.chars().count() != suffix.chars().count() + 1
                || !actual.chars().next().is_some_and(char::is_whitespace)
            {
                return false;
            }
            actual = actual.chars().skip(1).collect();
        }
        actual == suffix
    }
}

// Keep AX reads, selection changes and text submission distinct. A submitted
// key event is ordered with physical input, but its AX snapshot can still be stale.
trait TextField {
    fn selection(&self) -> Option<CFRange>;
    fn select(&self, range: CFRange) -> bool;
    fn matches_text(&self, range: CFRange, expected: &str) -> bool;
    fn selected_matches(&self, range: CFRange, expected: &str) -> bool;
    fn writable(&self) -> bool;
    fn write_selection(&self, text: &str) -> bool;
}

impl TextField for Focus {
    fn selection(&self) -> Option<CFRange> {
        attr_range(self.element, consts().selected_range)
    }

    fn select(&self, range: CFRange) -> bool {
        select_range(self.element, range)
    }

    fn matches_text(&self, range: CFRange, expected: &str) -> bool {
        ax_characters(self.element, range).is_some_and(|text| text.to_string() == expected)
    }

    fn selected_matches(&self, range: CFRange, expected: &str) -> bool {
        attr_string(self.element, consts().selected_text).map_or_else(
            || self.matches_text(range, expected),
            |text| text.to_string() == expected,
        )
    }

    fn writable(&self) -> bool {
        // Hermes reports AXSelectedText as writable and returns success,
        // but the composer keeps the original text. Use verified input.
        if self.hermes {
            return false;
        }
        let mut writable = 0u8;
        unsafe { AXUIElementIsAttributeSettable(self.element, consts().selected_text, &mut writable) };
        writable != 0
    }

    fn write_selection(&self, text: &str) -> bool {
        if crate::app::state::secure_input()
            || crate::app::state::frontmost_pid() != self.pid
            || !Self::capture(self.pid, None, crate::app::state::own_pid())
                .is_some_and(|fresh| self.matches(&fresh))
        {
            return false;
        }
        let value = ns_str(text);
        // A timeout may mean the host has already accepted the write.
        let error = unsafe {
            AXUIElementSetAttributeValue(
                self.element,
                consts().selected_text,
                Retained::as_ptr(&value).cast(),
            )
        };
        error == K_AX_ERROR_SUCCESS || error == K_AX_ERROR_CANNOT_COMPLETE
    }
}

fn replace_field_suffix(
    field: &impl TextField,
    suffix: &str,
    replacement: &str,
    post_input: Option<&mut dyn FnMut(CFRange) -> bool>,
) -> SuffixEdit {
    let Some(old) = field.selection() else {
        return SuffixEdit::Unchanged;
    };
    // The planner checked a collapsed caret. A new selection belongs to the user.
    if old.length != 0 {
        return SuffixEdit::Unchanged;
    }
    // A host can acknowledge an AX write while leaving the source selected.
    // Pick a single ordered key event before writing, never retry after a write.
    let prefer_input = post_input.is_some() && super::actions::fits_unicode_event(replacement);
    let writable = !prefer_input && field.writable();
    if suffix.is_empty() || replacement.is_empty() || (!writable && post_input.is_none()) {
        return SuffixEdit::Unchanged;
    }
    let length = suffix.encode_utf16().count() as isize;
    if old.location < length {
        return SuffixEdit::Unchanged;
    }
    let source = CFRange::make(old.location - length, length);
    // Some hosts publish selections asynchronously. Only wait while AX still
    // shows the previous range. Withdrawal shares the same time budget.
    let started = std::time::Instant::now();
    let settled = |previous, restoring: bool| {
        use std::time::Duration;
        let (waits, budget): (&[u64], _) = if restoring {
            (&[3], Duration::from_millis(56))
        } else {
            (&[2, 4, 7, 10, 13, 16], Duration::from_millis(52))
        };
        let mut range = field.selection();
        for &millis in waits {
            if range != Some(previous) {
                break;
            }
            let remaining = budget.saturating_sub(started.elapsed());
            if remaining.is_zero() && !restoring {
                break;
            }
            std::thread::sleep(Duration::from_millis(millis).min(remaining));
            range = field.selection();
        }
        range
    };
    let restore_caret = || {
        if field.select(old) && settled(source, true) == Some(old) {
            SuffixEdit::Unchanged
        } else {
            SuffixEdit::Unconfirmed
        }
    };
    // Undo our selection only before submitting an edit, while we still own it.
    let restore = || match field.selection() {
        Some(current) if current == old => SuffixEdit::Unchanged,
        Some(current) if current == source => restore_caret(),
        _ => SuffixEdit::Unconfirmed,
    };
    // Hosts that publish selection asynchronously may still report the old
    // caret after accepting our selection. Withdraw it explicitly, so a
    // fallback that deletes by key cannot hit a selection that lands late.
    let withdraw = || match field.selection() {
        Some(current) if current == old || current == source => restore_caret(),
        _ => SuffixEdit::Unconfirmed,
    };
    if !field.matches_text(source, suffix) {
        crate::app::state::log("field: source mismatch");
        return SuffixEdit::Unchanged;
    }
    if !field.select(source) {
        crate::app::state::log("field: selection refused");
        return withdraw();
    }
    let range = settled(old, false);
    let selected = range == Some(source);
    if !selected || !field.selected_matches(source, suffix) {
        crate::app::state::log(&format!(
            "field: selection not confirmed range_matches={selected}"
        ));
        return withdraw();
    }
    if !writable {
        return if post_input.is_some_and(|post| post(source)) {
            SuffixEdit::InputPosted
        } else {
            restore()
        };
    }

    let accepted = field.write_selection(replacement);
    crate::app::state::log(&format!("field: AX write accepted={accepted}"));
    if !accepted {
        return restore();
    }
    let output = CFRange::make(source.location, replacement.encode_utf16().count() as isize);
    if field.matches_text(output, replacement) {
        let end = CFRange::make(output.location + output.length, 0);
        return match field.selection() {
            Some(current) if current == end => SuffixEdit::Written,
            // The old text already matched this prefix. Do not move the
            // caret inside it while the write may still be pending.
            Some(_) if suffix.starts_with(replacement) => SuffixEdit::Accepted,
            Some(current)
                if (current == source
                    || current == output
                    || current == old
                    || current == CFRange::make(source.location, 0))
                    && field.select(end) =>
            {
                SuffixEdit::Written
            }
            _ => SuffixEdit::Unconfirmed,
        };
    }
    SuffixEdit::Accepted
}

fn terminal_value(reference: AXUIElementRef, caret: usize) -> Option<(Retained<NSString>, usize)> {
    let value = attr_string(reference, consts().value)?;
    let length = value.length();
    if length <= 32768 {
        let caret = if caret <= length { caret } else { usize::MAX };
        return Some((value, caret));
    }
    let end = if caret <= length {
        caret.saturating_add(4096).min(length)
    } else {
        length
    };
    let start = end.saturating_sub(32768);
    let caret = if (start..=end).contains(&caret) {
        caret - start
    } else {
        usize::MAX
    };
    let range = objc2_foundation::NSRange::new(start, end - start);
    Some((value.substringWithRange(range), caret))
}

fn select_range(reference: AXUIElementRef, range: CFRange) -> bool {
    // SAFETY: AXValue copies the range.
    let value = unsafe {
        AXValueCreate(
            K_AX_VALUE_TYPE_CF_RANGE,
            &range as *const CFRange as *const core::ffi::c_void,
        )
    };
    if value.is_null() {
        return false;
    }
    // SAFETY: the value is alive for the call.
    let error = unsafe { AXUIElementSetAttributeValue(reference, consts().selected_range, value) };
    cf_release(value);
    error == K_AX_ERROR_SUCCESS
}

fn find_terminal_areas(
    node: AXUIElementRef,
    found: &mut Vec<AXUIElementRef>,
    remaining: &mut usize,
    limit: usize,
) {
    if node.is_null() || *remaining == 0 || found.len() >= limit {
        return;
    }
    *remaining -= 1;
    let role = attr_string(node, consts().role);
    if role.is_some_and(|role| unsafe {
        CFEqual(&*role as *const NSString as CFTypeRef, consts().text_area_role)
    }) {
        found.push(retained(node));
        return;
    }
    let mut list = children(node, consts().visible_children);
    if list.is_empty() {
        list = children(node, consts().children);
    }
    for child in list {
        find_terminal_areas(child, found, remaining, limit);
        cf_release(child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn lazy_accessibility_exposes_the_focused_field_after_an_application_role_read() {
        let ready = Cell::new(false);
        let field = resolve_focus(
            41,
            || ready.get().then_some("field").ok_or(K_AX_ERROR_NO_VALUE),
            || {
                ready.set(true);
                true
            },
            || panic!("no manual request needed when a role read succeeds"),
        );
        assert_eq!(field, Some("field"));
    }

    #[test]
    fn delayed_focus_is_read_again_without_repeated_tree_requests() {
        let requests = Cell::new(0);
        let reads = Cell::new(0);
        let capture = || {
            resolve_focus(
                43,
                || {
                    reads.set(reads.get() + 1);
                    (reads.get() == 4).then_some("field").ok_or(K_AX_ERROR_NO_VALUE)
                },
                || {
                    requests.set(requests.get() + 1);
                    true
                },
                || (),
            )
        };
        assert_eq!(capture(), None);
        assert_eq!(reads.get(), 2);
        assert_eq!(capture(), None);
        assert_eq!(capture(), Some("field"));
        assert_eq!(requests.get(), 1);
    }

    #[test]
    fn known_focus_and_timeouts_do_not_trigger_extra_ax_calls() {
        for result in [Ok("field"), Err(K_AX_ERROR_CANNOT_COMPLETE)] {
            assert_eq!(
                resolve_focus(44, || result, || panic!("role read"), || panic!("manual request")),
                result.ok()
            );
        }
    }

    #[test]
    fn lagging_field_gets_one_more_read_before_any_write() {
        let mut reads = 0;
        let delayed = || {
            reads += 1;
            reads == 2
        };
        assert!(read_suffix(delayed, true));
        assert_eq!(reads, 2);
        let stale = || {
            reads += 1;
            false
        };
        assert!(!read_suffix(stale, false));
        assert_eq!(reads, 3);
    }

    // The editor can finish a paste before Accessibility publishes the new
    // value/selection. AX selection writes still affect the real caret.
    struct Editor {
        value: RefCell<Vec<u16>>,
        caret: Cell<CFRange>,
        selection_reads: Cell<usize>,
        stale_reads: Cell<usize>,
        published: RefCell<Option<(Vec<u16>, CFRange)>>,
        publish_after: Cell<Option<std::time::Instant>>,
        restoring: Cell<Option<CFRange>>,
        writable: bool,
        refuse_write: bool,
    }

    impl Editor {
        fn new(writable: bool) -> Self {
            let prefix = "🙂 проверка системы на пуш";
            Self {
                value: RefCell::new(format!("{prefix}хвост").encode_utf16().collect()),
                caret: Cell::new(CFRange::make(prefix.encode_utf16().count() as isize, 0)),
                selection_reads: Cell::new(0),
                stale_reads: Cell::new(0),
                published: RefCell::new(None),
                publish_after: Cell::new(None),
                restoring: Cell::new(None),
                writable,
                refuse_write: false,
            }
        }

        fn insert(&self, text: &str) {
            let range = self.caret.get();
            let start = range.location as usize;
            self.value
                .borrow_mut()
                .splice(start..start + range.length as usize, text.encode_utf16());
            self.caret.set(CFRange::make(
                range.location + text.encode_utf16().count() as isize,
                0,
            ));
        }

        fn accept_with_stale_ax(&self, text: &str) {
            *self.published.borrow_mut() = Some((self.value.borrow().clone(), self.caret.get()));
            self.insert(text);
        }

        fn type_ahead(&self) {
            self.published.borrow_mut().take();
            for key in ["и", " ", "я"] {
                self.insert(key);
            }
            assert_eq!(
                String::from_utf16(&self.value.borrow()).unwrap(),
                "🙂 проверка системы на push и яхвост"
            );
        }
    }

    impl TextField for Editor {
        fn selection(&self) -> Option<CFRange> {
            self.selection_reads.set(self.selection_reads.get() + 1);
            if let Some(previous) = self.restoring.take() {
                return Some(previous);
            }
            if self.caret.get().length > 0
                && (self.stale_reads.get() > 0
                    || self
                        .publish_after
                        .get()
                        .is_some_and(|t| t > std::time::Instant::now()))
            {
                self.stale_reads.set(self.stale_reads.get().saturating_sub(1));
                let selected = self.caret.get();
                return Some(CFRange::make(selected.location + selected.length, 0));
            }
            Some(
                self.published
                    .borrow()
                    .as_ref()
                    .map_or_else(|| self.caret.get(), |s| s.1),
            )
        }

        fn select(&self, range: CFRange) -> bool {
            if self.publish_after.get().is_some() && range.length == 0 {
                self.restoring.set(Some(self.caret.get()));
            }
            self.caret.set(range);
            true
        }

        fn matches_text(&self, range: CFRange, expected: &str) -> bool {
            let snapshot = self.published.borrow();
            let current = self.value.borrow();
            let value = snapshot.as_ref().map_or(current.as_slice(), |s| &s.0);
            let start = range.location as usize;
            value
                .get(start..start + range.length as usize)
                .is_some_and(|s| s.iter().copied().eq(expected.encode_utf16()))
        }

        fn selected_matches(&self, range: CFRange, expected: &str) -> bool {
            self.matches_text(range, expected)
        }

        fn writable(&self) -> bool {
            self.writable
        }

        fn write_selection(&self, text: &str) -> bool {
            if self.refuse_write {
                return false;
            }
            self.accept_with_stale_ax(text);
            true
        }
    }

    #[test]
    fn a_changed_selection_is_not_the_original_caret() {
        let editor = Editor::new(false);
        let old = editor.caret.get();
        editor.caret.set(CFRange::make(old.location - 3, 3));
        let result = replace_field_suffix(&editor, "пуш", "push", Some(&mut |_| panic!("unexpected input")));
        assert_eq!(result, SuffixEdit::Unchanged);
    }

    #[test]
    fn stalled_composer_limits_polling_and_restores_caret() {
        let editor = Editor::new(false);
        let old = editor.caret.get();
        editor.publish_after.set(Some(
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        ));
        let result = replace_field_suffix(&editor, "пуш", "push", Some(&mut |_| panic!("unexpected input")));
        assert_eq!(result, SuffixEdit::Unchanged);
        assert_eq!(editor.caret.get(), old);
        assert!(
            editor.selection_reads.get() <= 11,
            "{} reads",
            editor.selection_reads.get()
        );
    }

    #[test]
    fn composer_releases_space_when_delivery_is_cancelled() {
        let editor = Editor::new(false);
        editor.publish_after.set(Some(std::time::Instant::now()));
        let result = replace_field_suffix(&editor, "пуш", "push ", Some(&mut |_| false));
        assert_eq!(result, SuffixEdit::Unchanged);
        assert_eq!(editor.selection(), Some(editor.caret.get()));
        editor.insert(" ");
        assert_eq!(
            String::from_utf16_lossy(&editor.value.borrow()),
            "🙂 проверка системы на пуш хвост"
        );
    }

    #[test]
    fn protected_capture_is_not_a_transient_ax_failure() {
        assert!(Focus::checked_capture(42, None, 42).is_err());
    }

    #[test]
    fn short_edits_use_ordered_input_even_if_ax_claims_to_be_writable() {
        for (source, replacement) in [
            (" !", "!"),
            (" ?!", "?!"),
            ("ghbdtn!", "привет!"),
            ("пуш", "push"),
        ] {
            let editor = Editor::new(true);
            let input = format!("текст{source}");
            *editor.value.borrow_mut() = input.encode_utf16().collect();
            editor
                .caret
                .set(CFRange::make(input.encode_utf16().count() as isize, 0));
            let result = replace_field_suffix(
                &editor,
                source,
                replacement,
                Some(&mut |selected| {
                    assert_eq!(editor.caret.get(), selected);
                    editor.insert(replacement);
                    true
                }),
            );
            assert_eq!(result, SuffixEdit::InputPosted, "{source}");
            assert!(editor.published.borrow().is_none(), "unexpected AX write");
            editor.insert(" ");
            assert_eq!(
                String::from_utf16_lossy(&editor.value.borrow()),
                format!("текст{replacement} ")
            );
        }
    }

    #[test]
    fn first_space_survives_punctuation_cleanup_in_a_trimming_editor() {
        use macswitcher_core::phrase::{
            InputStyle, apply_changes, combine_changes, inverse_changes, plan_input,
        };

        for mark in ["!", "?", ".", ",", ":", ";", "…", "!?", "...", "!!!"] {
            let input = format!("готово {mark}");
            let line: Vec<_> = input.encode_utf16().collect();
            let plan = plan_input(
                &line,
                Vec::new(),
                &Default::default(),
                &Default::default(),
                InputStyle::Prose {
                    preceding: &[],
                    guess: &|_| Vec::new(),
                    lemma: &|_| None,
                },
                true,
            );
            let edits = combine_changes(plan.layout, &plan.terms);
            let changed = apply_changes(&line, &edits);
            assert_eq!(String::from_utf16_lossy(&changed), format!("готово{mark}"));
            let start = edits[0].start;
            let before = String::from_utf16(&line[start..]).unwrap();
            let after = String::from_utf16(&changed[start..]).unwrap();
            let (payload, consumed) = crate::app::actions::field_payload(after, true, false);
            let editor = Editor::new(false);
            *editor.value.borrow_mut() = format!("🙂 {input}хвост").encode_utf16().collect();
            let old = CFRange::make(format!("🙂 {input}").encode_utf16().count() as isize, 0);
            editor.caret.set(old);
            let result = replace_field_suffix(
                &editor,
                &before,
                &payload,
                Some(&mut |_| {
                    // A rich editor may strip trailing whitespace from a replacement.
                    editor.insert(payload.trim_end());
                    true
                }),
            );
            assert_eq!(result, SuffixEdit::InputPosted);
            if !consumed {
                editor.insert(" ");
            }
            assert_eq!(editor.caret.get(), old, "{input}");
            editor.insert("я");
            assert_eq!(
                String::from_utf16_lossy(&editor.value.borrow()),
                format!("🙂 готово{mark} яхвост")
            );
            let mut committed = changed;
            committed.push(b' ' as u16);
            let undone = apply_changes(&committed, &inverse_changes(&edits));
            assert_eq!(String::from_utf16_lossy(&undone), format!("{input} "));
        }
    }

    #[test]
    fn delayed_composer_keeps_space_after_punctuation() {
        let editor = Editor::new(false);
        *editor.value.borrow_mut() = "cjukfcty!".encode_utf16().collect();
        editor.caret.set(CFRange::make(9, 0));
        editor.publish_after.set(Some(
            std::time::Instant::now() + std::time::Duration::from_millis(34),
        ));
        let (payload, consumed) = crate::app::actions::field_payload("согласен!".into(), true, false);
        let result = replace_field_suffix(
            &editor,
            "cjukfcty!",
            &payload,
            Some(&mut |_| {
                editor.insert(&payload);
                true
            }),
        );
        assert_eq!(result, SuffixEdit::InputPosted);
        assert_eq!(String::from_utf16_lossy(&editor.value.borrow()), "согласен!");
        if !consumed {
            editor.insert(" ");
        }
        assert_eq!(editor.caret.get(), CFRange::make(10, 0));
        editor.insert("я");
        assert_eq!(String::from_utf16_lossy(&editor.value.borrow()), "согласен! я");
    }

    #[test]
    fn a_field_can_publish_its_selection_late_without_a_host_hint() {
        let editor = Editor::new(true);
        editor.stale_reads.set(2);
        let mut posts = 0;
        let result = replace_field_suffix(
            &editor,
            "пуш",
            "push",
            Some(&mut |range| {
                assert_eq!(editor.selection(), Some(range));
                posts += 1;
                editor.insert("push");
                true
            }),
        );
        assert_eq!(result, SuffixEdit::InputPosted);
        assert_eq!(posts, 1);
        editor.insert(" ");
        editor.type_ahead();
    }

    #[test]
    fn delayed_selection_is_verified_before_writing_once() {
        let editor = Editor::new(true);
        editor.stale_reads.set(1);
        assert_eq!(
            replace_field_suffix(&editor, "пуш", "push ", None),
            SuffixEdit::Accepted
        );
        editor.type_ahead();
    }

    #[test]
    fn automatic_paste_does_not_overwrite_a_rejected_selection_with_space() {
        let (payload, consumed) = crate::app::actions::field_payload("два слова".into(), true, false);
        for accepted in [false, true] {
            let editor = Editor::new(false);
            let result = replace_field_suffix(
                &editor,
                "пуш",
                &payload,
                Some(&mut |_| {
                    if accepted {
                        editor.insert(&payload);
                    }
                    true // Cmd-V was posted, not necessarily honored.
                }),
            );
            assert_eq!(result, SuffixEdit::InputPosted);
            if !consumed {
                editor.insert(" ");
            }
            let expected = if accepted { "два слова " } else { "пуш" };
            assert_eq!(
                String::from_utf16_lossy(&editor.value.borrow()),
                format!("🙂 проверка системы на {expected}хвост")
            );
        }
    }

    #[test]
    fn automatic_ax_write_includes_one_space_when_readback_lags() {
        for after in ["два слова", "abcdefghijklmnopqrstu"] {
            let editor = Editor::new(true);
            let (payload, consumed) = crate::app::actions::field_payload(after.into(), true, false);
            let result = replace_field_suffix(&editor, "пуш", &payload, Some(&mut |_| panic!("retry")));
            assert_eq!(result, SuffixEdit::Accepted);
            editor.insert("я");
            assert_eq!(
                String::from_utf16_lossy(&editor.value.borrow()),
                format!("🙂 проверка системы на {after} яхвост")
            );
            assert!(consumed);
        }
    }

    #[test]
    fn fast_typing_after_paste_with_stale_or_delayed_editor() {
        for already_inserted in [false, true] {
            let editor = Editor::new(false);
            let result = replace_field_suffix(
                &editor,
                "пуш",
                "push ",
                Some(&mut |source| {
                    assert_eq!(editor.caret.get(), source);
                    if already_inserted {
                        editor.accept_with_stale_ax("push ");
                    }
                    true
                }),
            );
            assert_eq!(result, SuffixEdit::InputPosted);
            if !already_inserted {
                editor.insert("push ");
            }
            editor.type_ahead();
        }
    }

    #[test]
    fn refused_ax_shortening_does_not_confirm_a_prefix() {
        let mut editor = Editor::new(true);
        editor.refuse_write = true;
        let source = "тест примеры";
        editor.insert(&format!(" {source}"));
        let old = editor.caret.get();
        let result = replace_field_suffix(&editor, source, "тест пример", Some(&mut |_| panic!("retry")));
        assert_eq!(result, SuffixEdit::Unchanged);
        assert_eq!(editor.caret.get(), old);
        editor.insert(" ");
        assert_eq!(
            String::from_utf16_lossy(&editor.value.borrow()),
            "🙂 проверка системы на пуш тест примеры хвост"
        );
    }

    #[test]
    fn accepted_ax_shortening_does_not_confirm_a_stale_prefix() {
        let editor = Editor::new(true);
        editor.insert(" тест пример ещё");
        let result = replace_field_suffix(&editor, "тест пример ещё", "тест пример ", None);
        assert_eq!(result, SuffixEdit::Accepted);
        editor.insert("я");
        assert_eq!(
            String::from_utf16_lossy(&editor.value.borrow()),
            "🙂 проверка системы на пуш тест пример яхвост"
        );
    }

    #[test]
    fn accepted_ax_write_preserves_caret_when_readback_lags() {
        let editor = Editor::new(true);
        assert_eq!(
            replace_field_suffix(&editor, "пуш", "push ", None),
            SuffixEdit::Accepted
        );
        editor.type_ahead();
    }

    #[test]
    fn failed_paste_restores_only_the_selection_it_created() {
        let editor = Editor::new(false);
        let old = editor.caret.get();
        let before = editor.value.borrow().clone();
        assert_eq!(
            replace_field_suffix(&editor, "пуш", "push ", Some(&mut |_| false)),
            SuffixEdit::Unchanged
        );
        assert_eq!(editor.caret.get(), old);
        assert_eq!(*editor.value.borrow(), before);

        let moved = CFRange::make(0, 0);
        let result = replace_field_suffix(
            &editor,
            "пуш",
            "push ",
            Some(&mut |_| {
                editor.select(moved);
                false
            }),
        );
        assert_eq!(result, SuffixEdit::Unconfirmed);
        assert_eq!(editor.caret.get(), moved);
        assert_eq!(*editor.value.borrow(), before);
    }
}
