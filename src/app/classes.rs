//! Objective-C delegate class: menu actions, table data sources, window
//! and shortcuts dispatch into the shared state.

use crate::app::events;
use crate::app::platform::ns_str;
use crate::app::state::{App, with_app};
use crate::app::windows;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{AnyThread, class, define_class, msg_send};
use objc2_app_kit::NSTableColumn;
use objc2_foundation::NSObjectProtocol;

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MacSwitcherDelegate"]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    impl Delegate {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &AnyObject) {
            with_app(|state| state.menu_needs_update(menu));
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn application_will_terminate(&self, _note: &AnyObject) {
            with_app(App::will_terminate);
        }

        #[unsafe(method(activated:))]
        fn activated(&self, _note: &AnyObject) {
            with_app(App::activated);
        }

        #[unsafe(method(layoutsChanged:))]
        fn layouts_changed(&self, _note: &AnyObject) {
            with_app(App::layouts_changed);
        }

        #[unsafe(method(requestAccess:))]
        fn request_access(&self, sender: *mut AnyObject) {
            let sender = unsafe { sender.as_ref() };
            with_app(|state| state.request_access(sender));
        }

        #[unsafe(method(openKeyboard:))]
        fn open_keyboard(&self, _sender: &AnyObject) {
            events::open_keyboard_settings();
        }

        #[unsafe(method(recordCorrection:))]
        fn record_correction(&self, _sender: &AnyObject) {
            record_shortcut(false);
        }

        #[unsafe(method(recordPrefix:))]
        fn record_prefix(&self, _sender: &AnyObject) {
            record_shortcut(true);
        }

        #[unsafe(method(showTmux:))]
        fn show_tmux(&self, _sender: &AnyObject) {
            events::show_tmux_help();
        }

        #[unsafe(method(openGlossary:))]
        fn open_glossary(&self, _sender: &AnyObject) {
            with_app(App::reset);
            windows::open_glossary(self);
        }

        #[unsafe(method(resetLanguage:))]
        fn reset_language(&self, _sender: &AnyObject) {
            with_app(App::reset_language);
        }

        #[unsafe(method(toggleSpelling:))]
        fn toggle_spelling(&self, _sender: &AnyObject) {
            with_app(App::toggle_spelling);
        }

        #[unsafe(method(togglePause:))]
        fn toggle_pause(&self, _sender: &AnyObject) {
            with_app(App::toggle_pause);
        }

        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self, _sender: &AnyObject) {
            events::toggle_login();
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: &AnyObject) {
            unsafe {
                let application: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                let _: () = msg_send![application, terminate: std::ptr::null::<AnyObject>()];
            }
        }

        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table: &AnyObject) -> isize {
            with_app(|state| state.glossary_rows()).unwrap_or_default()
        }

        #[unsafe(method(tableView:objectValueForTableColumn:row:))]
        fn table_value(
            &self,
            _table: &AnyObject,
            column: Option<&NSTableColumn>,
            row: isize,
        ) -> *mut AnyObject {
            let identifier = column.map(|column| column.identifier().to_string());
            let value = with_app(|state| {
                state
                    .glossary_window
                    .cell_value(&state.glossary, identifier.as_deref(), row)
            })
            .unwrap_or_default();
            Retained::autorelease_return(ns_str(&value)) as *mut AnyObject
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selection_changed(&self, _note: &AnyObject) {
            windows::glossary_selection_changed();
        }

        #[unsafe(method(add:))]
        fn add(&self, _sender: &AnyObject) {
            windows::glossary_edit(None);
        }

        #[unsafe(method(edit:))]
        fn edit(&self, _sender: &AnyObject) {
            if let Some(key) = with_app(|state| state.glossary_selected()).flatten() {
                windows::glossary_edit(Some(key));
            }
        }

        #[unsafe(method(remove:))]
        fn remove(&self, _sender: &AnyObject) {
            windows::glossary_remove();
        }
    }
);

impl Delegate {
    pub fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

pub fn keep_delegate() -> Retained<Delegate> {
    Delegate::new()
}

fn record_shortcut(prefix: bool) {
    let Some(mut shortcuts) = with_app(|state| {
        state.reset();
        state.shortcuts.clone()
    }) else {
        return;
    };
    shortcuts.record(prefix);
    with_app(|state| state.shortcuts = shortcuts);
}
