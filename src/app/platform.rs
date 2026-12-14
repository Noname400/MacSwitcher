//! Raw bindings to the system frameworks that the original Objective-C++ code
//! used: Carbon input sources, Accessibility, CoreGraphics event taps and the
//! few CoreFoundation helpers needed for manual memory management.

#![allow(non_upper_case_globals)]

use macswitcher_core::text::Text;
use objc2::rc::Retained;
use objc2_foundation::{NSRange, NSString};

pub type CFTypeRef = *const core::ffi::c_void;
pub type CFStringRef = *const core::ffi::c_void;
pub type CFArrayRef = *const core::ffi::c_void;
pub type CFDictionaryRef = *const core::ffi::c_void;
pub type CFDataRef = *const core::ffi::c_void;
pub type AXUIElementRef = *const core::ffi::c_void;
pub type AXValueRef = *const core::ffi::c_void;
pub type CGEventRef = *const core::ffi::c_void;
pub type CGEventTapProxy = *const core::ffi::c_void;
pub type CGEventTapRef = *const core::ffi::c_void;

pub const K_CG_SESSION_EVENT_TAP: u32 = 1;
pub const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
pub const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;
pub const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
pub const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

pub const K_CG_EVENT_KEY_DOWN: u32 = 10;
pub const K_CG_EVENT_KEY_UP: u32 = 11;
pub const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
pub const K_CG_EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
pub const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;

pub const K_CG_EVENT_TARGET_UNIX_PROCESS_ID: u32 = 40;
pub const K_CG_EVENT_SOURCE_USER_DATA: u32 = 42;
pub const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;
pub const K_CG_KEYBOARD_EVENT_KEYBOARD_TYPE: u32 = 10;
pub const K_CG_KEYBOARD_EVENT_AUTOREPEAT: u32 = 8;

pub const K_CG_EVENT_FLAG_ALPHA_SHIFT: u64 = 0x0001_0000;
pub const K_CG_EVENT_FLAG_SHIFT: u64 = 0x0002_0000;
pub const K_CG_EVENT_FLAG_CONTROL: u64 = 0x0004_0000;
pub const K_CG_EVENT_FLAG_ALTERNATE: u64 = 0x0008_0000;
pub const K_CG_EVENT_FLAG_COMMAND: u64 = 0x0010_0000;
pub const K_CG_EVENT_FLAG_SECONDARY_FN: u64 = 0x0080_0000;

pub const KVK_ANSI_A: u16 = 0x00;
pub const KVK_ANSI_V: u16 = 0x09;
pub const KVK_ANSI_B: u16 = 0x0B;
pub const KVK_ANSI_1: u16 = 0x12;
pub const KVK_ANSI_2: u16 = 0x13;
pub const KVK_RETURN: u16 = 0x24;
pub const KVK_TAB: u16 = 0x30;
pub const KVK_SPACE: u16 = 0x31;
pub const KVK_DELETE: u16 = 0x33;
pub const KVK_ESCAPE: u16 = 0x35;
pub const KVK_LEFT_ARROW: u16 = 0x7B;
pub const KVK_RIGHT_ARROW: u16 = 0x7C;
pub const KVK_UP_ARROW: u16 = 0x7E;
pub const KVK_HOME: u16 = 0x73;
pub const KVK_FORWARD_DELETE: u16 = 0x75;
pub const KVK_KEYPAD_ENTER: u16 = 0x4C;

pub const K_AX_ERROR_SUCCESS: i32 = 0;
pub const K_AX_ERROR_CANNOT_COMPLETE: i32 = -25_204;
pub const K_AX_ERROR_ATTRIBUTE_UNSUPPORTED: i32 = -25_205;
pub const K_AX_ERROR_NO_VALUE: i32 = -25_212;
pub const K_AX_ERROR_PARAMETERIZED_ATTRIBUTE_UNSUPPORTED: i32 = -25_213;

/// Carbon and CoreFoundation `Boolean` is an unsigned char. Rust's `bool`
/// must be exactly 0 or 1, so these calls are read as bytes.
pub type Boolean = u8;
pub const K_AX_VALUE_TYPE_CF_RANGE: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CFRange {
    pub location: isize,
    pub length: isize,
}

impl CFRange {
    pub fn make(location: isize, length: isize) -> Self {
        Self { location, length }
    }
}

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFRelease(cf: CFTypeRef);
    #[link_name = "CFEqual"]
    fn cf_equal_raw(a: CFTypeRef, b: CFTypeRef) -> Boolean;
    pub fn CFGetTypeID(cf: CFTypeRef) -> usize;
    pub fn CFMachPortCreateRunLoopSource(allocator: CFTypeRef, port: CFTypeRef, order: isize) -> CFTypeRef;
    pub fn CFRunLoopGetMain() -> CFTypeRef;
    pub static kCFRunLoopCommonModes: CFStringRef;
    pub fn CFRunLoopAddSource(runloop: CFTypeRef, source: CFTypeRef, mode: CFStringRef);
    pub fn CFRunLoopSourceInvalidate(source: CFTypeRef);
    pub fn CFMachPortInvalidate(port: CFTypeRef);
    pub fn CFArrayGetCount(array: CFArrayRef) -> isize;
    pub fn CFArrayGetTypeID() -> usize;
    pub fn CFArrayGetValueAtIndex(array: CFArrayRef, index: isize) -> CFTypeRef;
    pub fn CFDataGetBytePtr(data: CFDataRef) -> *const u8;
    pub fn CFDataGetLength(data: CFDataRef) -> isize;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: unsafe extern "C" fn(
            CGEventTapProxy,
            u32,
            CGEventRef,
            *mut core::ffi::c_void,
        ) -> CGEventRef,
        user_info: *mut core::ffi::c_void,
    ) -> CGEventTapRef;
    pub fn CGEventTapEnable(tap: CGEventTapRef, enable: bool);
    pub fn CGEventTapIsEnabled(tap: CGEventTapRef) -> bool;
    pub fn CGEventTapPostEvent(proxy: CGEventTapProxy, event: CGEventRef);
    pub fn CGEventPost(location: u32, event: CGEventRef);
    pub fn CGEventPostToPid(pid: i32, event: CGEventRef);
    pub fn CGEventCreateKeyboardEvent(source: CFTypeRef, code: u16, down: bool) -> CGEventRef;
    pub fn CGEventCreateCopy(event: CGEventRef) -> CGEventRef;
    pub fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    pub fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    pub fn CGEventGetFlags(event: CGEventRef) -> u64;
    pub fn CGEventSetFlags(event: CGEventRef, flags: u64);
    pub fn CGEventGetType(event: CGEventRef) -> u32;
    pub fn CGEventKeyboardSetUnicodeString(event: CGEventRef, length: usize, characters: *const u16);
    pub fn CGRequestListenEventAccess() -> bool;
    pub fn CGEventSourceFlagsState(state: i32) -> u64;
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    #[link_name = "AXIsProcessTrusted"]
    fn ax_is_process_trusted_raw() -> Boolean;
    #[link_name = "AXIsProcessTrustedWithOptions"]
    fn ax_is_process_trusted_with_options_raw(options: CFDictionaryRef) -> Boolean;
    pub fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
    pub fn AXUIElementSetMessagingTimeout(element: AXUIElementRef, timeout: f32) -> i32;
    pub fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    pub fn AXUIElementCopyParameterizedAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        parameter: CFTypeRef,
        value: *mut CFTypeRef,
    ) -> i32;
    pub fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> i32;
    pub fn AXUIElementIsAttributeSettable(
        element: AXUIElementRef,
        attribute: CFStringRef,
        settable: *mut u8,
    ) -> i32;
    pub fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> i32;
    pub fn AXValueCreate(value_type: u32, value: *const core::ffi::c_void) -> AXValueRef;
    #[link_name = "AXValueGetValue"]
    fn ax_value_get_value_raw(value: AXValueRef, value_type: u32, out: *mut core::ffi::c_void) -> Boolean;
    pub fn AXValueGetTypeID() -> usize;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    pub fn TISCopyCurrentKeyboardInputSource() -> CFTypeRef;
    pub fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> CFTypeRef;
    pub fn TISCreateInputSourceList(filter: CFDictionaryRef, include_all: bool) -> CFArrayRef;
    pub fn TISGetInputSourceProperty(source: CFTypeRef, key: CFStringRef) -> CFTypeRef;
    pub fn TISSelectInputSource(source: CFTypeRef) -> i32;
    pub fn UCKeyTranslate(
        layout: *const core::ffi::c_void,
        key_code: u16,
        key_action: u16,
        modifier_state: u32,
        keyboard_type: u32,
        options: u32,
        dead_key_state: *mut u32,
        max_length: usize,
        actual_length: *mut usize,
        characters: *mut u16,
    ) -> i32;
    #[link_name = "LMGetKbdType"]
    fn lm_get_kbd_type_raw() -> u8;
    #[link_name = "IsSecureEventInputEnabled"]
    fn is_secure_event_input_enabled_raw() -> Boolean;
    pub fn CopySymbolicHotKeys(out: *mut CFArrayRef) -> i32;
}

// Typed wrappers under the framework names, so call sites read as the C API.
#[allow(non_snake_case)]
pub unsafe fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> bool {
    unsafe { cf_equal_raw(a, b) != 0 }
}
#[allow(non_snake_case)]
pub unsafe fn AXIsProcessTrusted() -> bool {
    unsafe { ax_is_process_trusted_raw() != 0 }
}
#[allow(non_snake_case)]
pub unsafe fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool {
    unsafe { ax_is_process_trusted_with_options_raw(options) != 0 }
}
#[allow(non_snake_case)]
pub unsafe fn AXValueGetValue(value: AXValueRef, value_type: u32, out: *mut core::ffi::c_void) -> bool {
    unsafe { ax_value_get_value_raw(value, value_type, out) != 0 }
}
/// The C function returns `UInt8`; the upper bits of the register are not ours.
#[allow(non_snake_case)]
pub unsafe fn LMGetKbdType() -> u32 {
    u32::from(unsafe { lm_get_kbd_type_raw() })
}
#[allow(non_snake_case)]
pub unsafe fn IsSecureEventInputEnabled() -> bool {
    unsafe { is_secure_event_input_enabled_raw() != 0 }
}

pub const K_UC_KEY_ACTION_DOWN: u16 = 0;
pub const K_UC_KEY_ACTION_DISPLAY: u16 = 3;
pub const K_UC_KEY_TRANSLATE_NO_DEAD_KEYS: u32 = 1;
pub const CARBON_SHIFT: u32 = 0x0200;
pub const CARBON_ALPHA_LOCK: u32 = 0x0400;
pub const CARBON_COMMAND: u32 = 0x0100;
pub const CARBON_OPTION: u32 = 0x0800;
pub const CARBON_CONTROL: u32 = 0x1000;

// --- Read-only framework constants ---------------------------------------

pub struct Consts {
    pub focus_ui: CFStringRef,
    pub focus_window: CFStringRef,
    pub role: CFStringRef,
    pub subrole: CFStringRef,
    pub secure_field: CFStringRef,
    pub menu_bar: CFStringRef,
    pub children: CFStringRef,
    pub visible_children: CFStringRef,
    pub title: CFStringRef,
    pub identifier: CFStringRef,
    pub enabled: CFStringRef,
    pub selected_range: CFStringRef,
    pub visible_range: CFStringRef,
    pub value: CFStringRef,
    pub selected_text: CFStringRef,
    pub string_for_range: CFStringRef,
    pub attributed_for_range: CFStringRef,
    pub press: CFStringRef,
    pub text_area_role: CFStringRef,
    pub trusted_prompt: CFStringRef,
    pub tis_source_type: CFStringRef,
    pub tis_source_id: CFStringRef,
    pub tis_layout_data: CFStringRef,
    pub tis_languages: CFStringRef,
    pub tis_select_capable: CFStringRef,
    pub tis_keyboard_layout: CFStringRef,
    pub tis_changed: CFStringRef,
    pub hotkey_enabled: CFStringRef,
    pub hotkey_code: CFStringRef,
    pub hotkey_modifiers: CFStringRef,
}

// SAFETY: the framework constants are immutable, process-wide CFStringRefs.
unsafe impl Sync for Consts {}
unsafe impl Send for Consts {}

/// Framework attribute names are documented string constants. Creating the
/// equivalent CFStrings avoids linking private umbrella subframeworks.
fn cf(value: &str) -> CFStringRef {
    let string = ns_str(value);
    Retained::into_raw(string) as CFStringRef
}

pub fn consts() -> &'static Consts {
    static CONSTS: std::sync::OnceLock<Consts> = std::sync::OnceLock::new();
    CONSTS.get_or_init(|| Consts {
        focus_ui: cf("AXFocusedUIElement"),
        focus_window: cf("AXFocusedWindow"),
        role: cf("AXRole"),
        subrole: cf("AXSubrole"),
        secure_field: cf("AXSecureTextField"),
        menu_bar: cf("AXMenuBar"),
        children: cf("AXChildren"),
        visible_children: cf("AXVisibleChildren"),
        title: cf("AXTitle"),
        identifier: cf("AXIdentifier"),
        enabled: cf("AXEnabled"),
        selected_range: cf("AXSelectedTextRange"),
        visible_range: cf("AXVisibleCharacterRange"),
        value: cf("AXValue"),
        selected_text: cf("AXSelectedText"),
        string_for_range: cf("AXStringForRange"),
        attributed_for_range: cf("AXAttributedStringForRange"),
        press: cf("AXPress"),
        text_area_role: cf("AXTextArea"),
        trusted_prompt: cf("AXTrustedCheckOptionPrompt"),
        tis_source_type: cf("TISPropertyInputSourceType"),
        tis_source_id: cf("TISPropertyInputSourceID"),
        tis_layout_data: cf("TISPropertyUnicodeKeyLayoutData"),
        tis_languages: cf("TISPropertyInputSourceLanguages"),
        tis_select_capable: cf("TISPropertyInputSourceIsSelectCapable"),
        tis_keyboard_layout: cf("TISTypeKeyboardLayout"),
        tis_changed: cf("com.apple.Carbon.TISNotifyEnabledKeyboardInputSourcesChanged"),
        hotkey_enabled: cf("kHISymbolicHotKeyEnabled"),
        hotkey_code: cf("kHISymbolicHotKeyCode"),
        hotkey_modifiers: cf("kHISymbolicHotKeyModifiers"),
    })
}

// --- Object helpers -------------------------------------------------------

pub fn ns_str(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

pub fn text(value: &NSString) -> Text {
    let length = value.length();
    let mut buffer = vec![0u16; length];
    if length > 0 {
        let pointer = std::ptr::NonNull::new(buffer.as_mut_ptr()).expect("non-null buffer");
        // SAFETY: the buffer is large enough for the requested range.
        unsafe { value.getCharacters_range(pointer, NSRange::new(0, length)) };
    }
    buffer
}

pub fn string(value: &NSString) -> String {
    value.to_string()
}

/// Borrow a CoreFoundation string as `NSString` (toll-free bridged).
pub fn cf_string(value: CFStringRef) -> Option<&'static NSString> {
    if value.is_null() {
        None
    } else {
        // SAFETY: CoreFoundation strings and NSString are toll-free bridged.
        Some(unsafe { &*(value as *const NSString) })
    }
}

pub fn cf_owned(value: CFTypeRef) -> Option<Retained<objc2::runtime::AnyObject>> {
    if value.is_null() {
        None
    } else {
        // SAFETY: the caller hands over a +1 reference.
        unsafe { Retained::from_raw(value as *mut objc2::runtime::AnyObject) }
    }
}

pub fn cf_release(value: CFTypeRef) {
    if !value.is_null() {
        // SAFETY: releasing a value previously returned with an owned reference.
        unsafe { CFRelease(value) };
    }
}

pub fn cf_retain(value: CFTypeRef) -> CFTypeRef {
    if value.is_null() {
        value
    } else {
        // SAFETY: retaining a live CoreFoundation value.
        unsafe { CFRetain(value) }
    }
}

pub fn ax_attribute(element: AXUIElementRef, attribute: CFStringRef) -> Option<CFTypeRef> {
    if element.is_null() {
        return None;
    }
    let mut value: CFTypeRef = std::ptr::null();
    // SAFETY: the out pointer is valid and the element is alive.
    let error = unsafe { AXUIElementCopyAttributeValue(element, attribute, &mut value) };
    if error == K_AX_ERROR_SUCCESS && !value.is_null() {
        Some(value)
    } else {
        None
    }
}

pub fn ax_range(value: CFTypeRef) -> Option<CFRange> {
    if value.is_null() {
        return None;
    }
    // SAFETY: type checked against AXValue before reading.
    unsafe {
        if CFGetTypeID(value) != AXValueGetTypeID() {
            return None;
        }
        let mut range = CFRange::default();
        if !AXValueGetValue(
            value,
            K_AX_VALUE_TYPE_CF_RANGE,
            &mut range as *mut CFRange as *mut core::ffi::c_void,
        ) {
            return None;
        }
        if range.location < 0 || range.length < 0 {
            return None;
        }
        Some(range)
    }
}

pub fn ax_characters(element: AXUIElementRef, range: CFRange) -> Option<Retained<NSString>> {
    let start = usize::try_from(range.location).ok()?;
    let length = usize::try_from(range.length).ok()?;
    let parameter = unsafe {
        AXValueCreate(
            K_AX_VALUE_TYPE_CF_RANGE,
            &range as *const CFRange as *const core::ffi::c_void,
        )
    };
    if !parameter.is_null() {
        let mut value: CFTypeRef = std::ptr::null();
        let error = unsafe {
            AXUIElementCopyParameterizedAttributeValue(
                element,
                consts().string_for_range,
                parameter,
                &mut value,
            )
        };
        if matches!(
            error,
            K_AX_ERROR_PARAMETERIZED_ATTRIBUTE_UNSUPPORTED
                | K_AX_ERROR_ATTRIBUTE_UNSUPPORTED
                | K_AX_ERROR_NO_VALUE
        ) {
            cf_release(value);
            value = std::ptr::null();
            unsafe {
                AXUIElementCopyParameterizedAttributeValue(
                    element,
                    consts().attributed_for_range,
                    parameter,
                    &mut value,
                );
            }
        }
        cf_release(parameter);
        if let Some(object) = cf_owned(value) {
            match object.downcast::<NSString>() {
                Ok(text) => return Some(text),
                Err(other) => {
                    if let Ok(attributed) = other.downcast::<objc2_foundation::NSAttributedString>() {
                        return Some(attributed.string());
                    }
                }
            }
        }
    }

    // Some editors only expose the complete field value, even when they do
    // expose the selected range. Read the same range from that value.
    let value = cf_owned(ax_attribute(element, consts().value)?)?
        .downcast::<NSString>()
        .ok()?;
    let end = start.checked_add(length)?;
    if end > value.length() {
        return None;
    }
    Some(value.substringWithRange(objc2_foundation::NSRange::new(start, length)))
}
