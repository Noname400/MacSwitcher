//! Application entry: creates the menu bar item, installs the event tap and
//! runs the AppKit event loop.

pub mod actions;
pub mod classes;
pub mod events;
pub mod focus;
pub mod layouts;
pub mod morphology;
pub mod platform;
pub mod shortcuts;
pub mod state;
pub mod ui;
pub mod windows;

use crate::app::platform::*;
use crate::app::state::{App, install, load_glossary, with_app};
use macswitcher_core::engine::Word;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSBundle, NSString, NSUserDefaults};

pub fn version_label() -> String {
    let version = concat!("MacSwitcher ", env!("CARGO_PKG_VERSION"));
    let build = NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&ns_str("CFBundleVersion"))
        .and_then(|value| value.downcast::<NSString>().ok());
    match build {
        Some(build) => format!("{version} ({build})"),
        None => version.to_owned(),
    }
}

pub fn probe() {
    let mut layouts = layouts::Layouts::new();
    layouts.refresh();
    println!(
        "source={:?} other={:?} supports={}",
        layouts.source_id(),
        layouts.other_id(),
        layouts.supports_current_language()
    );
    // SAFETY: Carbon keyboard type query.
    let keyboard = unsafe { LMGetKbdType() };
    let map = layouts.character_map(keyboard).clone();
    println!("keyboard={keyboard} pairs={}", map.len());
    println!("q->{:?} f->{:?}", map.get(&('q' as u16)), map.get(&('f' as u16)));
    println!("session flags={:#x}", unsafe { CGEventSourceFlagsState(0) });
    println!("hid flags={:#x}", unsafe { CGEventSourceFlagsState(1) });
    println!("select_other={}", layouts.select_other());
    println!(
        "after: source={:?} other={:?}",
        layouts.source_id(),
        layouts.other_id()
    );
}

fn walk(element: CFTypeRef, depth: usize, budget: &mut usize, out: &mut Vec<String>) {
    if element.is_null() || *budget == 0 || depth > 5 {
        return;
    }
    *budget -= 1;
    let value = ax_attribute(element, consts().role);
    let role = value
        .and_then(|value| {
            let object = cf_owned(value)?;
            object.downcast::<objc2_foundation::NSString>().ok()
        })
        .map(|value| value.to_string())
        .unwrap_or_else(|| "?".into());
    let range = ax_attribute(element, consts().selected_range)
        .and_then(ax_range)
        .map(|range| format!("{}..{}", range.location, range.length))
        .unwrap_or_default();
    let value_len = ax_attribute(element, consts().value)
        .and_then(cf_owned)
        .and_then(|object| object.downcast::<objc2_foundation::NSString>().ok())
        .map(|value| value.length())
        .unwrap_or(0);
    out.push(format!(
        "{}{} range={} value={}",
        "  ".repeat(depth),
        role,
        range,
        value_len
    ));
    let list = ax_attribute(element, consts().children);
    if let Some(list) = list {
        // SAFETY: the attribute is a CFArray of AX elements.
        unsafe {
            let count = CFArrayGetCount(list);
            for index in 0..count {
                if *budget == 0 {
                    break;
                }
                walk(CFArrayGetValueAtIndex(list, index), depth + 1, budget, out);
            }
            CFRelease(list);
        }
    }
}

pub fn probe_tree() {
    let Some(front) = state::frontmost_app() else {
        println!("no frontmost app");
        return;
    };
    let app_ptr = Retained::as_ptr(&front) as *mut AnyObject;
    let pid = unsafe { msg_send![app_ptr, processIdentifier] };
    let bundle = actions::bundle_id(app_ptr);
    println!("app pid={pid} bundle={bundle:?}");
    let application = unsafe { AXUIElementCreateApplication(pid) };
    if application.is_null() {
        println!("no ax application");
        return;
    }
    request_tree(application);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut budget = 80usize;
    let mut out = Vec::new();
    for key in [consts().focus_ui, consts().focus_window] {
        if let Some(root) = ax_attribute(application, key) {
            walk(root, 0, &mut budget, &mut out);
            cf_release(root);
        }
    }
    for line in out {
        println!("{line}");
    }
    cf_release(application);
}

fn request_tree(application: AXUIElementRef) {
    // SAFETY: both callers hold the application reference for this call.
    unsafe {
        let manual: *mut AnyObject = msg_send![objc2::class!(NSNumber), numberWithBool: true];
        let attribute = ns_str("AXManualAccessibility");
        AXUIElementSetAttributeValue(application, Retained::as_ptr(&attribute).cast(), manual.cast());
    }
}

pub fn probe_ax() {
    let Some(front) = state::frontmost_app() else {
        println!("no frontmost app");
        return;
    };
    let app_ptr = Retained::as_ptr(&front) as *mut AnyObject;
    let pid = unsafe { msg_send![app_ptr, processIdentifier] };
    let bundle = actions::bundle_id(app_ptr);
    println!("app pid={pid} bundle={bundle:?}");
    match focus::Focus::capture(pid, bundle.as_deref(), state::own_pid()) {
        Some(focus) => {
            println!("{}", focus.debug_dump());
            let selected = focus.selected_phrase();
            println!("selected={selected:?}");
            println!("can_replace_test={}", focus.can_replace("test", true, false));
        }
        None => println!("capture failed"),
    }
}

pub fn current_source() {
    let mut layouts = layouts::Layouts::new();
    layouts.refresh();
    println!("{:?}", layouts.source_id());
}

pub fn select_source(id: &str) -> bool {
    // SAFETY: enumerating installed input sources and selecting a match.
    unsafe {
        let list = TISCreateInputSourceList(std::ptr::null(), true);
        if list.is_null() {
            return false;
        }
        let mut selected = false;
        let count = CFArrayGetCount(list);
        for index in 0..count {
            let source = CFArrayGetValueAtIndex(list, index);
            let property = TISGetInputSourceProperty(source, consts().tis_source_id);
            if let Some(value) = cf_string(property)
                && value.to_string() == id
            {
                selected = TISSelectInputSource(source) == 0;
                break;
            }
        }
        CFRelease(list);
        if !selected {
            return false;
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    let mut layouts = layouts::Layouts::new();
    layouts.refresh();
    layouts.source_id().as_deref() == Some(id)
}

pub fn caps() {
    // SAFETY: synthetic caps-lock event on the HID tap.
    unsafe {
        let down = CGEventCreateKeyboardEvent(std::ptr::null(), 57, true);
        CGEventPost(0, down);
        let up = CGEventCreateKeyboardEvent(std::ptr::null(), 57, false);
        CGEventPost(0, up);
        CFRelease(down);
        CFRelease(up);
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    println!("hid flags={:#x}", unsafe { CGEventSourceFlagsState(1) });
}

pub fn run() -> i32 {
    state::log(&format!("start {}", version_label()));
    let ns_app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    unsafe {
        let _: bool = msg_send![ns_app, setActivationPolicy: 1isize];
    }
    let defaults = NSUserDefaults::standardUserDefaults();
    let lists = match state::bundled_word_lists() {
        Ok(lists) => lists,
        Err(error) => {
            state::log(&error);
            eprintln!("MacSwitcher: {error}");
            return 1;
        }
    };
    let glossary = load_glossary();
    let language = macswitcher_core::candidates::LanguageProfile::restore(
        defaults.integerForKey(&ns_str("languageBalance")),
    );
    let state = App {
        saved_balance: language.balance(),
        language,
        layouts: Default::default(),
        shortcuts: Default::default(),
        personal_words: macswitcher_core::phrase::glossary_words(&glossary),
        glossary,
        morphology: morphology::Morphology::new(),
        words: lists.words,
        tools: lists.tools,
        typos: lists.typos,
        recent: Default::default(),
        boundaries: Default::default(),
        last_line: Default::default(),
        last_changes: Vec::new(),
        pending_input_switch: None,
        prefix_original: None,
        prefix_latin: None,
        prefix_code: 0,
        prefix_owner: 0,
        saved_clipboard: None,
        paste_generation: 0,
        terminal_timer: None,
        terminal_job: None,
        terminal_keys: Vec::new(),
        terminal_pid: 0,
        terminal_warning: false,
        pid: 0,
        keyboard: 0,
        last_key: 0.0,
        paused: defaults.boolForKey(&ns_str("paused")),
        spelling_enabled: !defaults.boolForKey(&ns_str("disableSpellingSuggestions")),
        swallow_key_up: -1,
        prefix: false,
        status_item: None,
        menu: None,
        tap: std::ptr::null(),
        tap_proxy: std::ptr::null(),
        tap_source: std::ptr::null(),
        timer: None,
        glossary_window: Default::default(),
        starting_source: None,
        starting_other: None,
        word: Word::default(),
        focus: None,
        delegate: None,
    };
    install(state);

    let delegate = classes::keep_delegate();
    let delegate_object: Retained<AnyObject> = unsafe { Retained::cast_unchecked(delegate.clone()) };
    with_app(|state| state.delegate = Some(delegate_object));
    unsafe {
        let _: () = msg_send![ns_app, setDelegate: &*delegate];
    }

    // Status bar item.
    unsafe {
        let bar: *mut AnyObject = msg_send![class!(NSStatusBar), systemStatusBar];
        let item: Retained<AnyObject> = msg_send![bar, statusItemWithLength: -1.0f64];
        let image: *mut AnyObject = msg_send![class!(NSImage), imageNamed: &*ns_str("SwitchKeyTemplate")];
        if !image.is_null() {
            let _: () = msg_send![image, setTemplate: true];
            let button: *mut AnyObject = msg_send![&*item, button];
            if !button.is_null() {
                let _: () = msg_send![button, setImage: image];
                let _: () = msg_send![button, setAccessibilityLabel: &*ns_str("MacSwitcher")];
            }
        }
        let menu = ui::new_menu("MacSwitcher");
        let _: () = msg_send![&*menu, setDelegate: &*delegate];
        let _: () = msg_send![&*item, setMenu: &*menu];
        with_app(|state| {
            state.status_item = Some(item);
            state.menu = Some(menu.clone());
        });
        // Build the menu once so that a broken selector or missing framework
        // constant fails at launch instead of on the first click.
        with_app(|state| state.menu_needs_update(&menu));
    }

    // Workspace and input-source notifications.
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let center: *mut AnyObject = msg_send![workspace, notificationCenter];
        for name in [
            "NSWorkspaceDidActivateApplicationNotification",
            "NSWorkspaceSessionDidResignActiveNotification",
            "NSWorkspaceActiveSpaceDidChangeNotification",
        ] {
            let _: () = msg_send![
                center,
                addObserver: &*delegate,
                selector: ui::selector("activated:"),
                name: &*ns_str(name),
                object: std::ptr::null::<AnyObject>()
            ];
        }
        let distributed: *mut AnyObject = msg_send![class!(NSDistributedNotificationCenter), defaultCenter];
        // kTISNotifyEnabledKeyboardInputSourcesChanged, plus the name older
        // system components still post for the same change.
        let official = cf_string(consts().tis_changed).expect("input source notification");
        let legacy = ns_str("AppleEnabledInputSourcesChangedNotification");
        for name in [official, &*legacy] {
            let _: () = msg_send![
                distributed,
                addObserver: &*delegate,
                selector: ui::selector("layoutsChanged:"),
                name: name,
                object: std::ptr::null::<AnyObject>()
            ];
        }
    }

    let block = block2::RcBlock::new(move |_: std::ptr::NonNull<objc2_foundation::NSTimer>| {
        with_app(App::tick);
    });
    let timer =
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, true, &block) };
    with_app(|state| {
        state.timer = Some(unsafe { Retained::cast_unchecked(timer) });
        if !state.paused {
            state.request_access(None);
        }
        state.tick();
    });

    unsafe {
        let _: () = msg_send![ns_app, run];
    }
    0
}
