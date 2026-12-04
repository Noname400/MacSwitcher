//! Small AppKit helpers shared by the menu, alert and window code.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{class, msg_send};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::ffi::CString;

use crate::app::platform::ns_str;

pub const ALERT_FIRST_BUTTON: isize = 1000;
pub const ALERT_SECOND_BUTTON: isize = 1001;
pub const MODAL_OK: isize = 1;
pub const CONTROL_STATE_ON: isize = 1;

pub fn selector(name: &str) -> Sel {
    let name = CString::new(name).expect("selector without NUL");
    Sel::register(name.as_c_str())
}

pub fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

pub fn new_alert() -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSAlert), new] }
}

pub fn set_message(alert: &AnyObject, title: &str, detail: &str) {
    unsafe {
        let _: () = msg_send![alert, setMessageText: &*ns_str(title)];
        let _: () = msg_send![alert, setInformativeText: &*ns_str(detail)];
    }
}

pub fn add_button(alert: &AnyObject, title: &str) -> Retained<AnyObject> {
    unsafe { msg_send![alert, addButtonWithTitle: &*ns_str(title)] }
}

pub fn run_alert(alert: &AnyObject) -> isize {
    unsafe { msg_send![alert, runModal] }
}

pub fn message(title: &str, detail: &str) {
    let alert = new_alert();
    set_message(&alert, title, detail);
    run_alert(&alert);
}

pub fn label(text: &str) -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSTextField), labelWithString: &*ns_str(text)] }
}

pub fn wrapping_label(text: &str) -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSTextField), wrappingLabelWithString: &*ns_str(text)] }
}

pub fn plain_view(frame: NSRect) -> Retained<AnyObject> {
    unsafe {
        let view: Retained<AnyObject> = msg_send![class!(NSView), new];
        let _: () = msg_send![&*view, setFrame: frame];
        view
    }
}

pub fn text_field(frame: NSRect) -> Retained<AnyObject> {
    unsafe {
        let field: Retained<AnyObject> = msg_send![class!(NSTextField), new];
        let _: () = msg_send![&*field, setFrame: frame];
        field
    }
}

pub fn set_frame(view: &AnyObject, frame: NSRect) {
    unsafe {
        let _: () = msg_send![view, setFrame: frame];
    }
}

pub fn add_subview(view: &AnyObject, child: &AnyObject) {
    unsafe {
        let _: () = msg_send![view, addSubview: child];
    }
}

pub fn set_accessibility_label(view: &AnyObject, label: &str) {
    unsafe {
        let _: () = msg_send![view, setAccessibilityLabel: &*ns_str(label)];
    }
}

pub fn set_string_value(field: &AnyObject, value: &str) {
    unsafe {
        let _: () = msg_send![field, setStringValue: &*ns_str(value)];
    }
}

pub fn string_value(field: &AnyObject) -> String {
    unsafe {
        let value: *mut NSString = msg_send![field, stringValue];
        if value.is_null() {
            String::new()
        } else {
            (*value).to_string()
        }
    }
}

pub fn set_placeholder(field: &AnyObject, value: &str) {
    unsafe {
        let _: () = msg_send![field, setPlaceholderString: &*ns_str(value)];
    }
}

pub fn button(title: &str, target: &AnyObject, action: &str) -> Retained<AnyObject> {
    unsafe {
        msg_send![
            class!(NSButton),
            buttonWithTitle: &*ns_str(title),
            target: target,
            action: selector(action)
        ]
    }
}

pub fn size_to_fit(button: &AnyObject) {
    unsafe {
        let _: () = msg_send![button, sizeToFit];
    }
}

pub fn frame(view: &AnyObject) -> NSRect {
    unsafe { msg_send![view, frame] }
}

pub fn set_origin(view: &AnyObject, x: f64, y: f64) {
    unsafe {
        let _: () = msg_send![view, setFrameOrigin: NSPoint::new(x, y)];
    }
}

pub fn activate_ignoring_other_apps() {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
    }
}

pub fn scroll_view(frame: NSRect) -> Retained<AnyObject> {
    unsafe {
        let scroll: Retained<AnyObject> = msg_send![class!(NSScrollView), new];
        let _: () = msg_send![&*scroll, setFrame: frame];
        scroll
    }
}

pub fn table_view(frame: NSRect) -> Retained<AnyObject> {
    unsafe {
        let table: Retained<AnyObject> = msg_send![class!(NSTableView), new];
        let _: () = msg_send![&*table, setFrame: frame];
        table
    }
}

pub fn table_column(identifier: &str, title: &str, width: f64) -> Retained<AnyObject> {
    unsafe {
        let column: Retained<AnyObject> = msg_send![class!(NSTableColumn), new];
        let _: () = msg_send![&*column, setIdentifier: &*ns_str(identifier)];
        let _: () = msg_send![&*column, setTitle: &*ns_str(title)];
        let _: () = msg_send![&*column, setWidth: width];
        let _: () = msg_send![&*column, setEditable: false];
        column
    }
}

pub fn attach_menu(item: &AnyObject, menu: &AnyObject) {
    unsafe {
        let _: () = msg_send![item, setSubmenu: menu];
    }
}

pub fn menu_item(title: &str, action: Option<&str>, key: &str) -> Retained<AnyObject> {
    unsafe {
        let item: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
        let _: () = msg_send![&*item, setTitle: &*ns_str(title)];
        let _: () = msg_send![&*item, setKeyEquivalent: &*ns_str(key)];
        if let Some(action) = action {
            let _: () = msg_send![&*item, setAction: selector(action)];
        }
        item
    }
}

pub fn new_menu(title: &str) -> Retained<AnyObject> {
    unsafe {
        let menu: Retained<AnyObject> = msg_send![class!(NSMenu), new];
        let _: () = msg_send![&*menu, setTitle: &*ns_str(title)];
        menu
    }
}

pub fn add_menu_item(menu: &AnyObject, item: &AnyObject) {
    unsafe {
        let _: () = msg_send![menu, addItem: item];
    }
}

pub fn set_state(item: &AnyObject, state: isize) {
    unsafe {
        let _: () = msg_send![item, setState: state];
    }
}

pub fn set_title(item: &AnyObject, title: &str) {
    unsafe {
        let _: () = msg_send![item, setTitle: &*ns_str(title)];
    }
}

pub fn set_target(item: &AnyObject, target: &AnyObject) {
    unsafe {
        let _: () = msg_send![item, setTarget: target];
    }
}

pub fn separator() -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSMenuItem), separatorItem] }
}
