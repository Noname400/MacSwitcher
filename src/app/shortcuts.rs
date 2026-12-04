//! The correction shortcut and the optional tmux prefix, including recording
//! a new combination and detecting conflicts with the system.

use crate::app::platform::*;
use crate::app::{ui, layouts};
use macswitcher_core::shortcuts::Chord;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_app_kit::{NSEvent, NSEventMask};
use objc2_foundation::{NSDictionary, NSUserDefaults, NSString};
use std::cell::Cell;
use std::ffi::c_void;

const CTRL: u64 = K_CG_EVENT_FLAG_CONTROL;
const SHIFT: u64 = K_CG_EVENT_FLAG_SHIFT;
const OPT: u64 = K_CG_EVENT_FLAG_ALTERNATE;
const CMD: u64 = K_CG_EVENT_FLAG_COMMAND;

pub const DEFAULT_CORRECTION: Chord = Chord {
    code: KVK_SPACE,
    modifiers: CTRL | SHIFT,
};
pub const DEFAULT_PREFIX: Chord = Chord {
    code: KVK_ANSI_B,
    modifiers: CTRL,
};
pub const ALTERNATIVE_PREFIX: Chord = Chord {
    code: KVK_ANSI_A,
    modifiers: CTRL,
};
pub const NO_PREFIX: Chord = Chord {
    code: u16::MAX,
    modifiers: 0,
};

const FUNCTION_KEYS: [u16; 20] = [
    0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71,
    0x6A, 0x40, 0x4F, 0x50, 0x5A,
];

pub fn function_key(code: u16) -> u32 {
    FUNCTION_KEYS
        .iter()
        .position(|&key| key == code)
        .map(|index| index as u32 + 1)
        .unwrap_or(0)
}

pub fn chord_flags(flags: u64, code: u16) -> u64 {
    let mut mask = CTRL | SHIFT | OPT | CMD;
    if function_key(code) == 0 {
        mask |= K_CG_EVENT_FLAG_SECONDARY_FN;
    }
    flags & mask
}

fn name(key: Chord) -> String {
    if key == NO_PREFIX {
        return "не задан".to_string();
    }
    let mut label = String::new();
    if key.modifiers & CTRL != 0 {
        label.push('⌃');
    }
    if key.modifiers & OPT != 0 {
        label.push('⌥');
    }
    if key.modifiers & SHIFT != 0 {
        label.push('⇧');
    }
    if key.modifiers & CMD != 0 {
        label.push('⌘');
    }
    if key.code == KVK_SPACE {
        return format!("{label}Пробел");
    }
    let function = function_key(key.code);
    if function != 0 {
        return format!("{label}F{function}");
    }
    if let Some(chars) = layouts::ascii_display_character(key.code) {
        let text = String::from_utf16_lossy(&chars).to_uppercase();
        return format!("{label}{text}");
    }
    format!("{label}Клавиша {}", key.code)
}

fn load(key: &str, fallback: Chord) -> Chord {
    let defaults = NSUserDefaults::standardUserDefaults();
    let Some(saved) = defaults.dictionaryForKey(&ns_str(key)) else {
        return fallback;
    };
    let code = saved.objectForKey(&ns_str("code"));
    let modifiers = saved.objectForKey(&ns_str("modifiers"));
    let (Some(code), Some(modifiers)) = (code, modifiers) else {
        return fallback;
    };
    unsafe {
        Chord {
            code: msg_send![&*code, unsignedShortValue],
            modifiers: msg_send![&*modifiers, unsignedLongLongValue],
        }
    }
}

fn save(key: &str, chord: Chord) {
    use objc2_foundation::NSMutableDictionary;
    let dictionary: Retained<NSMutableDictionary<NSString, AnyObject>> = NSMutableDictionary::new();
    let code: Retained<AnyObject> = unsafe { msg_send![class!(NSNumber), numberWithUnsignedShort: chord.code] };
    let modifiers: Retained<AnyObject> =
        unsafe { msg_send![class!(NSNumber), numberWithUnsignedLongLong: chord.modifiers] };
    unsafe {
        let _: () = msg_send![&*dictionary, setObject: &*code, forKey: &*ns_str("code")];
        let _: () = msg_send![&*dictionary, setObject: &*modifiers, forKey: &*ns_str("modifiers")];
    }
    let defaults = NSUserDefaults::standardUserDefaults();
    unsafe {
        let _: () = msg_send![&*defaults, setObject: &*dictionary, forKey: &*ns_str(key)];
    }
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
pub struct Shortcuts {
    pub correction: Chord,
    pub extra: Option<Chord>,
}

fn is_prefix(correction: Chord, extra: Option<Chord>, key: Chord) -> bool {
    let _ = correction;
    key == DEFAULT_PREFIX || key == ALTERNATIVE_PREFIX || extra == Some(key)
}

fn conflict(correction: Chord, extra: Option<Chord>, key: Chord) -> Option<&'static str> {
    if is_prefix(correction, extra, key) {
        return Some("Это префикс tmux.");
    }
    let voice_over = unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let responds: bool = msg_send![workspace, respondsToSelector: objc2::sel!(voiceOverEnabled)];
        if responds {
            let enabled: bool = msg_send![workspace, voiceOverEnabled];
            enabled
        } else {
            let responds: bool =
                msg_send![workspace, respondsToSelector: objc2::sel!(isVoiceOverEnabled)];
            if responds {
                let enabled: bool = msg_send![workspace, isVoiceOverEnabled];
                enabled
            } else {
                false
            }
        }
    };
    if (key.modifiers & (CTRL | OPT)) == (CTRL | OPT) && voice_over {
        return Some("Сочетание использует модификаторы включённого VoiceOver.");
    }
    if key.modifiers & CMD != 0 && (key.code == KVK_TAB || key.code == KVK_SPACE) {
        return Some("Это системная команда macOS.");
    }
    if (key.modifiers == CMD || key.modifiers == (CMD | SHIFT))
        && matches!(
            key.code,
            0x00 | 0x08 | 0x09 | 0x07 | 0x06 | 0x0C | 0x0D | 0x04 | 0x2E | 0x01 | 0x03 | 0x2D
                | 0x1F | 0x23
        )
    {
        return Some("Это стандартная команда приложения macOS.");
    }
    let mut carbon = 0u32;
    if key.modifiers & CTRL != 0 {
        carbon |= CARBON_CONTROL;
    }
    if key.modifiers & OPT != 0 {
        carbon |= CARBON_OPTION;
    }
    if key.modifiers & CMD != 0 {
        carbon |= CARBON_COMMAND;
    }
    if key.modifiers & SHIFT != 0 {
        carbon |= CARBON_SHIFT;
    }
    let mut list: CFArrayRef = std::ptr::null();
    if unsafe { CopySymbolicHotKeys(&mut list) } == 0 && !list.is_null() {
        // SAFETY: the array contains hot key dictionaries.
        let count = unsafe { CFArrayGetCount(list) };
        let mut found = false;
        for index in 0..count {
            let entry = unsafe { CFArrayGetValueAtIndex(list, index) };
            let dictionary = unsafe { &*(entry as *const NSDictionary<NSString, AnyObject>) };
            let enabled = dictionary.objectForKey(cf_string(consts().hotkey_enabled).unwrap());
            let code = dictionary.objectForKey(cf_string(consts().hotkey_code).unwrap());
            let modifiers = dictionary.objectForKey(cf_string(consts().hotkey_modifiers).unwrap());
            if let (Some(enabled), Some(code), Some(modifiers)) = (enabled, code, modifiers) {
                let enabled: bool = unsafe { msg_send![&*enabled, boolValue] };
                let code: u32 = unsafe { msg_send![&*code, unsignedIntValue] };
                let modifiers: u32 = unsafe { msg_send![&*modifiers, unsignedIntValue] };
                if enabled && code == key.code as u32 && modifiers == carbon {
                    found = true;
                    break;
                }
            }
        }
        cf_release(list);
        if found {
            return Some("Сочетание назначено в настройках клавиатуры macOS.");
        }
    }
    None
}

impl Shortcuts {
    pub fn new() -> Self {
        Self {
            correction: load("correctionShortcut", DEFAULT_CORRECTION),
            extra: load_optional("tmuxPrefix"),
        }
    }

    pub fn correction_name(&self) -> String {
        name(self.correction)
    }

    pub fn prefix_name(&self) -> String {
        name(self.extra.unwrap_or(NO_PREFIX))
    }

    pub fn is_prefix(&self, key: Chord) -> bool {
        is_prefix(self.correction, self.extra, key)
    }

    pub fn conflict(&self, key: Chord) -> Option<&'static str> {
        conflict(self.correction, self.extra, key)
    }

    pub fn record(&mut self, prefix: bool) {
        let alert = ui::new_alert();
        ui::set_message(
            &alert,
            if prefix {
                "Дополнительный префикс tmux"
            } else {
                "Сочетание для исправления"
            },
            if prefix {
                "Нажмите свой префикс из настроек tmux. Ctrl+B и Ctrl+A уже распознаются."
            } else {
                "Нажмите новое сочетание клавиш. Оно будет действовать в обеих раскладках."
            },
        );
        let initial_name = if prefix {
            self.prefix_name()
        } else {
            self.correction_name()
        };
        let status = ui::wrapping_label(&initial_name);
        ui::set_frame(&status, ui::rect(0.0, 0.0, 320.0, 38.0));
        unsafe {
            let _: () = msg_send![&*alert, setAccessoryView: &*status];
        }
        ui::add_button(&alert, "Отмена");
        ui::add_button(
            &alert,
            if prefix {
                "Убрать дополнительный"
            } else {
                "По умолчанию"
            },
        );

        let selected = std::rc::Rc::new(Cell::new(
            if prefix {
                self.extra.unwrap_or(NO_PREFIX)
            } else {
                self.correction
            },
        ));
        let correction = self.correction;
        let extra = self.extra;
        let window: *mut AnyObject = unsafe { msg_send![&*alert, window] };
        let status_for_block = status.clone();
        let selected_for_block = selected.clone();
        let block = RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let event = unsafe { event.as_ref() };
            let event_window: *mut AnyObject = unsafe { msg_send![event, window] };
            if event_window != window {
                return event as *const NSEvent as *mut NSEvent;
            }
            let code: u16 = unsafe { msg_send![event, keyCode] };
            let modifiers: u64 = unsafe { msg_send![event, modifierFlags] };
            if code == KVK_ESCAPE && modifiers & (CTRL | OPT | CMD | SHIFT) == 0 {
                return event as *const NSEvent as *mut NSEvent;
            }
            let key = Chord {
                code,
                modifiers: chord_flags(modifiers, code),
            };
            if key.modifiers & K_CG_EVENT_FLAG_SECONDARY_FN != 0
                || (key.modifiers & (CTRL | OPT | CMD) == 0 && function_key(key.code) == 0)
            {
                ui::set_string_value(
                    &status_for_block,
                    "Добавьте Control, Option или Command либо нажмите F-клавишу.",
                );
                return std::ptr::null_mut();
            }
            let problem = if prefix {
                if key == correction {
                    Some("Это сочетание для исправления.")
                } else {
                    None
                }
            } else {
                conflict(correction, extra, key)
            };
            if let Some(problem) = problem {
                ui::set_string_value(&status_for_block, problem);
                return std::ptr::null_mut();
            }
            selected_for_block.set(key);
            unsafe {
                let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                let _: () = msg_send![app, stopModalWithCode: ui::MODAL_OK];
            }
            std::ptr::null_mut()
        });
        ui::activate_ignoring_other_apps();
        let response = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block)
        };
        let modal = ui::run_alert(&alert);
        if let Some(monitor) = response {
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
        let mut choice = selected.get();
        if modal == ui::ALERT_SECOND_BUTTON {
            choice = if prefix { NO_PREFIX } else { DEFAULT_CORRECTION };
        } else if modal != ui::MODAL_OK {
            return;
        }
        if prefix {
            self.extra = if choice == NO_PREFIX { None } else { Some(choice) };
            save("tmuxPrefix", self.extra.unwrap_or(NO_PREFIX));
        } else {
            self.correction = choice;
            save("correctionShortcut", choice);
        }
        let _ = std::ptr::null::<c_void>();
    }
}

fn load_optional(key: &str) -> Option<Chord> {
    let chord = load(key, NO_PREFIX);
    if chord == NO_PREFIX {
        None
    } else {
        Some(chord)
    }
}

