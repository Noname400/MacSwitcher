//! Installed keyboard layouts: current and alternative input sources, the
//! character map between them and physical key lookup.

use crate::app::platform::*;
use macswitcher_core::engine::Key;
use macswitcher_core::phrase::CharMap;
use macswitcher_core::text::Text;
use objc2::rc::Retained;
use std::collections::HashMap;

pub struct Layouts {
    map: CharMap,
    physical: HashMap<u16, Key>,
    map_keyboard: u32,
    source: Option<CFTypeRef>,
    other: Option<CFTypeRef>,
    last_layout: HashMap<String, String>,
}

#[cfg(test)]
#[test]
fn punctuation_maps_to_letters_in_either_layout_order() {
    for reverse in [false, true] {
        let mut keys = Layouts::new();
        for (code, a, b) in [(43, ',', 'б'), (47, '.', 'ю'), (65, '.', ','), (26, '&', '.')] {
            let (a, b) = if reverse { (b, a) } else { (a, b) };
            keys.record_pair(code, 0, a as u16, b as u16);
        }
        for (a, b, code) in [(',', 'б', 43), ('.', 'ю', 47)] {
            assert_eq!(keys.map[&(a as u16)], b as u16);
            assert_eq!(keys.map[&(b as u16)], a as u16);
            assert_eq!(keys.physical[&(a as u16)].code, code);
        }
    }
}

impl Default for Layouts {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Layouts {
    fn drop(&mut self) {
        self.invalidate();
    }
}

fn property(source: CFTypeRef, key: CFStringRef) -> CFTypeRef {
    if source.is_null() {
        return std::ptr::null();
    }
    // SAFETY: both arguments come from the Carbon input source API.
    unsafe { TISGetInputSourceProperty(source, key) }
}

fn property_string(source: CFTypeRef, key: CFStringRef) -> Option<String> {
    cf_string(property(source, key)).map(string)
}

fn language(source: CFTypeRef) -> Option<String> {
    let kind = property(source, consts().tis_source_type);
    if kind.is_null()
        || !unsafe { CFEqual(kind, consts().tis_keyboard_layout) }
        || property(source, consts().tis_layout_data).is_null()
    {
        return None;
    }
    let languages = property(source, consts().tis_languages);
    if languages.is_null() {
        return None;
    }
    // SAFETY: the property is a CFArray of language identifiers.
    let first = unsafe {
        if CFArrayGetCount(languages) == 0 {
            std::ptr::null()
        } else {
            CFArrayGetValueAtIndex(languages, 0)
        }
    };
    let tag = cf_string(first)?;
    let base = tag.to_string();
    let base = base.split('-').next().unwrap_or("");
    if base == "ru" || base == "en" {
        Some(base.to_string())
    } else {
        None
    }
}

impl Layouts {
    /// Only use the map prepared for this planning pass.
    pub fn active_map(&self) -> Option<&CharMap> {
        self.other.as_ref().map(|_| &self.map)
    }

    pub fn new() -> Self {
        Self {
            map: CharMap::new(),
            physical: HashMap::new(),
            map_keyboard: 0,
            source: None,
            other: None,
            last_layout: HashMap::new(),
        }
    }

    pub fn source_id(&self) -> Option<String> {
        self.source
            .and_then(|source| property_string(source, consts().tis_source_id))
    }

    pub fn other_id(&self) -> Option<String> {
        self.other
            .and_then(|source| property_string(source, consts().tis_source_id))
    }

    pub fn supports_current_language(&self) -> bool {
        self.source.is_some_and(|source| language(source).is_some())
    }

    pub fn invalidate(&mut self) {
        for source in [self.source.take(), self.other.take()].into_iter().flatten() {
            cf_release(source);
        }
        self.map.clear();
    }

    pub fn refresh(&mut self) {
        // SAFETY: owned copy of the current input source.
        let active = unsafe { TISCopyCurrentKeyboardInputSource() };
        if active.is_null() {
            return;
        }
        let active_id = property_string(active, consts().tis_source_id);
        if active_id.is_some() && active_id == self.source_id() {
            cf_release(active);
            return;
        }
        self.map.clear();
        if let Some(old) = self.source.take() {
            cf_release(old);
        }
        if let Some(old) = self.other.take() {
            cf_release(old);
        }
        self.source = Some(active);
        let Some(tag) = language(active) else {
            return;
        };
        let Some(active_id) = active_id else {
            return;
        };
        self.last_layout.insert(tag.clone(), active_id);
        let wanted = if tag == "ru" { "en" } else { "ru" };

        let filter = filter_dictionary();
        // SAFETY: the filter is a valid CFDictionary and the result is owned.
        let list = unsafe { TISCreateInputSourceList(Retained::as_ptr(&filter) as CFDictionaryRef, false) };
        if list.is_null() {
            return;
        }
        // SAFETY: the list is a CFArray of input sources.
        let count = unsafe { CFArrayGetCount(list) };
        for index in 0..count {
            let candidate = unsafe { CFArrayGetValueAtIndex(list, index) };
            if language(candidate).as_deref() != Some(wanted) {
                continue;
            }
            if self.other.is_none() {
                self.other = Some(cf_retain(candidate));
            }
            let id = property_string(candidate, consts().tis_source_id);
            if id.is_some() && id == self.last_layout.get(wanted).cloned() {
                if let Some(old) = self.other.take() {
                    cf_release(old);
                }
                self.other = Some(cf_retain(candidate));
                break;
            }
        }
        cf_release(list);
    }

    pub fn character_map(&mut self, keyboard: u32) -> &CharMap {
        if !self.map.is_empty() && keyboard == self.map_keyboard {
            return &self.map;
        }
        self.map.clear();
        self.map_keyboard = keyboard;
        self.physical.clear();
        for flags in [0u64, K_CG_EVENT_FLAG_SHIFT] {
            for code in 0..128u16 {
                let a = self.character_for_key(code, flags, keyboard, false);
                let b = self.character_for_key(code, flags, keyboard, true);
                self.record_pair(code, flags, a, b);
            }
        }
        &self.map
    }

    fn record_pair(&mut self, code: u16, flags: u64, a: u16, b: u16) {
        // A keypad decimal or shifted symbol can duplicate a letter key's
        // punctuation. Prefer the letter pairing regardless of active layout.
        let letter = |c| macswitcher_core::text::russian(c) || macswitcher_core::text::english(c);
        for (original, alternate) in [(a, b), (b, a)] {
            if original == 0 {
                continue;
            }
            let key = Key {
                code,
                flags,
                original,
                alternate,
            };
            if alternate == 0 || alternate == original {
                self.physical.entry(original).or_insert(key);
                continue;
            }
            if self
                .map
                .get(&original)
                .is_none_or(|&old| !letter(old) && letter(alternate))
            {
                self.map.insert(original, alternate);
                self.physical.insert(original, key);
            }
        }
    }

    pub fn key_for_character(&mut self, c: u16, keyboard: u32) -> Key {
        self.character_map(keyboard);
        self.physical.get(&c).copied().unwrap_or_default()
    }

    pub fn select_for_character(&mut self, c: u16) -> bool {
        self.refresh();
        self.select_for_character_from_cache(c)
    }

    pub(super) fn select_for_character_from_cache(&mut self, c: u16) -> bool {
        let wanted = if (0x410..=0x44f).contains(&c) || c == 0x451 || c == 0x401 {
            "ru"
        } else {
            "en"
        };
        language(self.source.unwrap_or(std::ptr::null())).as_deref() == Some(wanted)
            || (language(self.other.unwrap_or(std::ptr::null())).as_deref() == Some(wanted)
                && self.select_other())
    }

    pub fn select_other(&mut self) -> bool {
        let (Some(other), Some(target)) = (self.other, self.other_id()) else {
            return false;
        };
        let previous = self.source_id();
        // Do not swap cached pointers on a successful request: the active
        // source can still be the old one. Never override a third source.
        for attempt in 0..2 {
            if attempt != 0 && (self.source_id() != previous || self.other != Some(other)) {
                break;
            }
            // SAFETY: `other` is still held by this Layouts instance.
            let result = unsafe { TISSelectInputSource(other) };
            self.refresh();
            if self.source_id().as_ref() == Some(&target) {
                return true;
            }
            if attempt == 0 && result == 0 {
                std::thread::sleep(std::time::Duration::from_millis(2));
                self.refresh();
                if self.source_id().as_ref() == Some(&target) {
                    return true;
                }
            }
        }
        crate::app::state::log("layout: source change not confirmed");
        false
    }

    pub fn character_for_key(&self, key: u16, flags: u64, keyboard: u32, other: bool) -> u16 {
        let source = if other { self.other } else { self.source };
        let Some(source) = source else {
            return 0;
        };
        let data = property(source, consts().tis_layout_data);
        if data.is_null() {
            return 0;
        }
        // SAFETY: the property is CFData holding a UCKeyboardLayout.
        let (bytes, length) = unsafe { (CFDataGetBytePtr(data), CFDataGetLength(data)) };
        if bytes.is_null() || length <= 0 {
            return 0;
        }
        let mut modifiers = 0u32;
        if flags & K_CG_EVENT_FLAG_SHIFT != 0 {
            modifiers |= CARBON_SHIFT;
        }
        if flags & K_CG_EVENT_FLAG_ALPHA_SHIFT != 0 {
            modifiers |= CARBON_ALPHA_LOCK;
        }
        let mut dead = 0u32;
        let mut chars = [0u16; 4];
        let mut count = 0usize;
        // SAFETY: the layout data stays alive while the input source is kept.
        let status = unsafe {
            UCKeyTranslate(
                bytes as *const core::ffi::c_void,
                key,
                K_UC_KEY_ACTION_DOWN,
                modifiers >> 8,
                keyboard,
                K_UC_KEY_TRANSLATE_NO_DEAD_KEYS,
                &mut dead,
                4,
                &mut count,
                chars.as_mut_ptr(),
            )
        };
        if status == 0 && count == 1 && chars[0] > 0x20 && chars[0] < 0xF700 {
            chars[0]
        } else {
            0
        }
    }
}

/// Character produced by the ASCII-capable layout, used for shortcut names.
pub fn ascii_display_character(key: u16) -> Option<Text> {
    {
        // SAFETY: owned copy of the ASCII-capable layout.
        let source = unsafe { TISCopyCurrentASCIICapableKeyboardLayoutInputSource() };
        if source.is_null() {
            return None;
        }
        let data = property(source, consts().tis_layout_data);
        let mut result = None;
        if !data.is_null() {
            let mut dead = 0u32;
            let mut chars = [0u16; 4];
            let mut count = 0usize;
            let bytes = unsafe { CFDataGetBytePtr(data) };
            let keyboard = unsafe { LMGetKbdType() };
            let status = unsafe {
                UCKeyTranslate(
                    bytes as *const core::ffi::c_void,
                    key,
                    K_UC_KEY_ACTION_DISPLAY,
                    0,
                    keyboard,
                    K_UC_KEY_TRANSLATE_NO_DEAD_KEYS,
                    &mut dead,
                    4,
                    &mut count,
                    chars.as_mut_ptr(),
                )
            };
            if status == 0 && count > 0 && chars[0] > 32 && chars[0] < 127 {
                result = Some(chars[..count].to_vec());
            }
        }
        cf_release(source);
        result
    }
}

fn filter_dictionary() -> objc2::rc::Retained<objc2_foundation::NSMutableDictionary> {
    use objc2::class;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSMutableDictionary;

    let dictionary: Retained<NSMutableDictionary> = NSMutableDictionary::new();
    // SAFETY: toll-free bridged CoreFoundation strings and NSNumber.
    unsafe {
        let key = cf_string(consts().tis_source_type).expect("Carbon string");
        let value = cf_string(consts().tis_keyboard_layout).expect("Carbon string");
        let _: () = msg_send![&*dictionary, setObject: value, forKey: key];
        let key = cf_string(consts().tis_select_capable).expect("Carbon string");
        let number: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: true];
        let _: () = msg_send![&*dictionary, setObject: &*number, forKey: key];
    }
    dictionary
}
