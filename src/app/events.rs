//! The event tap callback, key classification, the status menu and the
//! one-second status tick.

use crate::app::actions::{CASE_FLAGS, COMMAND_FLAGS, EVENT_TAG, REPLAY_TAG, bundle_id};
use crate::app::focus::{Focus, is_terminal, manual_by_default};
use crate::app::platform::*;
use crate::app::shortcuts::chord_flags;
use crate::app::state::{App, frontmost_pid, log, monotonic, own_pid, secure_input, with_app};
use crate::app::ui;
use macswitcher_core::engine::Key;
use macswitcher_core::shortcuts::{Chord, KeyUse, key_use};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use std::ffi::c_void;

const SECURE_INPUT_STATUS: &str = "Защищённый ввод macOS. Исправления временно приостановлены";

pub(super) fn update_status_timer(slot: &mut Option<Retained<AnyObject>>, paused: bool) {
    if paused {
        if let Some(timer) = slot.take() {
            unsafe {
                let _: () = msg_send![&*timer, invalidate];
            }
        }
    } else if slot.is_none() {
        let block = block2::RcBlock::new(move |_: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            with_app(App::tick);
        });
        let timer = unsafe {
            objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, true, &block)
        };
        timer.setTolerance(0.1);
        *slot = Some(unsafe { Retained::cast_unchecked(timer) });
    }
}

#[cfg(test)]
#[test]
fn pause_stops_only_the_status_timer() {
    let mut timer = None;
    update_status_timer(&mut timer, true);
    assert!(timer.is_none());
    update_status_timer(&mut timer, false);
    let active = timer.clone().unwrap();
    update_status_timer(&mut timer, false);
    assert_eq!(
        Retained::as_ptr(&active),
        Retained::as_ptr(timer.as_ref().unwrap())
    );
    update_status_timer(&mut timer, true);
    assert!(timer.is_none());
    let valid: bool = unsafe { msg_send![&*active, isValid] };
    assert!(!valid);
}

unsafe extern "C" fn tap_callback(
    proxy: CGEventTapProxy,
    type_: u32,
    event: CGEventRef,
    _context: *mut c_void,
) -> CGEventRef {
    objc2::rc::autoreleasepool(|_| with_app(|state| state.handle(proxy, type_, event)).unwrap_or(event))
}

#[cfg(test)]
#[test]
fn permission_panel_never_prompts_while_paused_or_ready() {
    assert!(access_action(true, false, false).is_none());
    assert!(access_action(false, true, true).is_none());
    assert_eq!(
        access_action(false, false, false),
        Some("Разрешить универсальный доступ…")
    );
    assert_eq!(
        access_action(false, true, false),
        Some("Запросить доступ к клавиатуре…")
    );
}

fn access_action(paused: bool, trusted: bool, installed: bool) -> Option<&'static str> {
    if paused {
        None
    } else if !trusted {
        Some("Разрешить универсальный доступ…")
    } else if !installed {
        Some("Запросить доступ к клавиатуре…")
    } else {
        None
    }
}

pub fn show_access() {
    let trusted = unsafe { AXIsProcessTrusted() };
    let Some((paused, installed)) = with_app(|state| (state.paused, !state.tap.is_null())) else {
        return;
    };
    let action = access_action(paused, trusted, installed);
    let status = if paused {
        "Исправления приостановлены. Возобновите их в меню ↔."
    } else if !trusted {
        "Разрешите универсальный доступ, чтобы проверять текст у курсора и заменять слова."
    } else if !installed {
        "Универсальный доступ разрешён. Обработка клавиш пока не запущена."
    } else {
        "Универсальный доступ разрешён. Обработка клавиш включена."
    };
    let diagnostics = if crate::app::state::diagnostics_active() {
        "Диагностика включена: технические статусы записываются в debug.log без текста и кодов клавиш."
    } else {
        "Запись диагностического журнала выключена."
    };
    // Do not hold the App borrow during the modal event loop.
    ui::activate_ignoring_other_apps();
    let alert = ui::new_alert();
    ui::set_message(
        &alert,
        "Доступ и конфиденциальность",
        &format!(
            "{status}\n\nMacSwitcher обрабатывает ввод на этом Mac. Чтобы исправлять слова в других приложениях, он отслеживает клавиши и проверяет активное поле. При защищённом вводе macOS исправления останавливаются.\n\nДля длинных замен и терминала временно используется буфер обмена. Личный словарь и языковой баланс хранятся в настройках.\n\n{diagnostics}"
        ),
    );
    if let Some(title) = action {
        ui::add_button(&alert, title);
        ui::add_button(&alert, "Не сейчас");
        if ui::run_alert(&alert) == ui::ALERT_FIRST_BUTTON {
            with_app(|state| {
                if access_action(
                    state.paused,
                    unsafe { AXIsProcessTrusted() },
                    !state.tap.is_null(),
                ) == action
                {
                    state.request_access();
                }
            });
        }
    } else {
        ui::add_button(&alert, "Готово");
        ui::run_alert(&alert);
    }
}

impl App {
    pub fn install_tap(&mut self) {
        if !self.tap.is_null() || self.paused {
            return;
        }
        // SAFETY: trust state query without arguments.
        if !unsafe { AXIsProcessTrusted() } {
            static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !ONCE.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log("tap: accessibility not granted");
            }
            return;
        }
        let mask = (1u64 << K_CG_EVENT_KEY_DOWN)
            | (1u64 << K_CG_EVENT_KEY_UP)
            | (1u64 << K_CG_EVENT_LEFT_MOUSE_DOWN)
            | (1u64 << K_CG_EVENT_RIGHT_MOUSE_DOWN)
            | (1u64 << K_CG_EVENT_OTHER_MOUSE_DOWN);
        // SAFETY: the callback lives for the process lifetime and the context is
        // unused because state lives in a process-wide slot.
        let tap = unsafe {
            CGEventTapCreate(
                K_CG_SESSION_EVENT_TAP,
                K_CG_HEAD_INSERT_EVENT_TAP,
                K_CG_EVENT_TAP_OPTION_DEFAULT,
                mask,
                tap_callback,
                std::ptr::null_mut(),
            )
        };
        if tap.is_null() {
            log("tap: CGEventTapCreate returned null");
            return;
        }
        // SAFETY: run loop source creation for the tap owned above.
        let source = unsafe { CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0) };
        if source.is_null() {
            unsafe { CFMachPortInvalidate(tap) };
            cf_release(tap);
            log("tap: failed to create run loop source");
            return;
        }
        self.tap = tap;
        self.tap_source = source;
        unsafe {
            CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
        }
        log("tap: installed");
    }

    fn request_access(&mut self) {
        let prompt = unsafe { number_with_bool(true) };
        let dictionary = unsafe { dictionary_with_object(prompt, consts().trusted_prompt) };
        // SAFETY: the dictionary is a valid AX options dictionary.
        let trusted = unsafe { AXIsProcessTrustedWithOptions(dictionary) };
        // `prompt` is autoreleased (+0); only the dictionary is owned here.
        unsafe { CFRelease(dictionary as CFTypeRef) };
        log(&format!("request_access trusted={trusted}"));
        if trusted {
            self.install_tap();
            if self.tap.is_null() && !self.paused {
                unsafe { CGRequestListenEventAccess() };
            }
        } else {
            open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
        }
    }

    pub fn tick(&mut self) {
        let balance = self.language.balance();
        if balance != self.saved_balance {
            let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
            defaults.setInteger_forKey(balance, &ns_str("languageBalance"));
            self.saved_balance = balance;
        }
        if self.tap.is_null() && !self.paused {
            self.install_tap();
        } else if !self.tap.is_null() && !self.paused && !unsafe { CGEventTapIsEnabled(self.tap) } {
            // macOS disables a tap that answered too slowly. The callback
            // normally re-enables it; this covers a missed notification.
            log("tap: found disabled, enabling again");
            unsafe { CGEventTapEnable(self.tap, true) };
        }
        let secure = secure_input();
        if self.last_key != 0.0 && (secure || (!self.prefix && monotonic() - self.last_key > 30.0)) {
            self.reset();
        }
        let Some(item) = self.status_item.as_ref() else {
            return;
        };
        unsafe {
            let button: *mut AnyObject = msg_send![&**item, button];
            if button.is_null() {
                return;
            }
            let (status, title) = if self.paused {
                ("Исправления на паузе", "Ⅱ")
            } else if self.terminal_warning {
                ("Проверьте строку в терминале после прерванной замены", "!")
            } else if self.tap.is_null() {
                ("Требуется доступ к клавиатуре", "!")
            } else if secure {
                (SECURE_INPUT_STATUS, "🔒")
            } else {
                ("Русская и английская раскладки", "")
            };
            let current: *mut AnyObject = msg_send![button, accessibilityValue];
            let same = !current.is_null()
                && (*current)
                    .downcast_ref::<objc2_foundation::NSString>()
                    .is_some_and(|value| value.to_string() == status);
            if !same {
                let _: () = msg_send![button, setTitle: &*ns_str(title)];
                let position = if title.is_empty() { 1usize } else { 2usize };
                let _: () = msg_send![button, setImagePosition: position];
                let tooltip = format!("MacSwitcher · {status}");
                let _: () = msg_send![button, setToolTip: &*ns_str(&tooltip)];
                let _: () = msg_send![button, setAccessibilityValue: &*ns_str(status)];
            }
        }
    }

    pub fn handle(&mut self, proxy: CGEventTapProxy, type_: u32, event: CGEventRef) -> CGEventRef {
        self.tap_proxy = proxy;
        let result = self.handle_event(proxy, type_, event);
        self.tap_proxy = std::ptr::null();
        result
    }

    fn handle_event(&mut self, proxy: CGEventTapProxy, type_: u32, event: CGEventRef) -> CGEventRef {
        if type_ == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT || type_ == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT {
            self.reset();
            self.swallow_key_up = -1;
            if !self.tap.is_null() && !self.paused {
                unsafe { CGEventTapEnable(self.tap, true) };
            }
            return event;
        }
        if event.is_null() {
            return event;
        }
        if unsafe { CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA) } == EVENT_TAG {
            return event;
        }
        let tag = unsafe { CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA) };
        if tag & !(u32::MAX as i64) == REPLAY_TAG {
            let owner = tag as u32 as i32;
            if frontmost_pid() != owner || secure_input() {
                return std::ptr::null();
            }
        }
        if self.terminal_job.is_some() && (type_ == K_CG_EVENT_KEY_DOWN || type_ == K_CG_EVENT_KEY_UP) {
            let key = unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) } as u16;
            if type_ == K_CG_EVENT_KEY_UP && self.swallow_key_up == key as i32 {
                self.swallow_key_up = -1;
                return std::ptr::null();
            }
            // Keep ordinary typing ordered while the terminal is echoing the paste.
            // Replay Enter after the edit so it can't submit the temporary line.
            // Navigation, shortcuts and a focus change interrupt the edit.
            let flags = unsafe { CGEventGetFlags(event) };
            let held = Chord {
                code: key,
                modifiers: chord_flags(flags, key),
            };
            if frontmost_pid() == self.terminal_pid
                && !secure_input()
                && (flags & COMMAND_FLAGS == 0 || held == self.shortcuts.correction)
                && key != KVK_TAB
                && key != KVK_ESCAPE
                && key < KVK_HOME
                && self.terminal_keys.len() < 64
            {
                let copy = unsafe { CGEventCreateCopy(event) };
                if !copy.is_null() {
                    self.terminal_keys.push(copy);
                    return std::ptr::null();
                }
            }
            self.reset();
        }
        if type_ != K_CG_EVENT_KEY_DOWN && type_ != K_CG_EVENT_KEY_UP {
            self.reset();
            return event;
        }
        let code = unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) } as u16;
        if self.prefix_original.is_some() && (code != self.prefix_code || type_ == K_CG_EVENT_KEY_UP) {
            self.restore_prefix_layout();
        }
        if type_ == K_CG_EVENT_KEY_UP {
            if self.swallow_key_up == code as i32 {
                self.swallow_key_up = -1;
                return std::ptr::null();
            }
            return event;
        }
        if self.paused || secure_input() {
            self.reset();
            return event;
        }

        let Some(front) = crate::app::state::frontmost_app() else {
            self.reset();
            return event;
        };
        let app_ptr = Retained::as_ptr(&front) as *mut AnyObject;
        let pid = unsafe { msg_send![app_ptr, processIdentifier] };
        let now = monotonic();
        if pid != self.pid || (!self.prefix && now - self.last_key > 30.0) {
            self.reset();
        }
        self.pid = pid;
        self.last_key = now;
        let flags = unsafe { CGEventGetFlags(event) };
        if pid == own_pid() {
            self.reset();
            return event;
        }
        let key = Chord {
            code,
            modifiers: chord_flags(flags, code),
        };
        // A held correction key must never repeat an edit or trigger the host app.
        if self.swallow_key_up == code as i32 {
            if unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_AUTOREPEAT) } != 0 {
                return std::ptr::null();
            }
            self.swallow_key_up = -1;
        }
        let bundle = bundle_id(app_ptr);
        // A standard input-source switch changes letters without moving the caret.
        if !self.prefix
            && key != self.shortcuts.correction
            && code == KVK_SPACE
            && (key.modifiers == K_CG_EVENT_FLAG_CONTROL
                || key.modifiers == (K_CG_EVENT_FLAG_CONTROL | K_CG_EVENT_FLAG_ALTERNATE))
        {
            self.layouts.refresh();
            self.pending_input_switch = self.layouts.source_id();
            self.word.clear();
            self.last_changes.clear();
            return event;
        }
        let use_key = key_use(
            key,
            self.shortcuts.correction,
            manual_by_default(bundle.as_deref()),
            self.prefix,
            self.shortcuts.is_prefix(key),
            flags & (COMMAND_FLAGS | K_CG_EVENT_FLAG_SECONDARY_FN) != 0,
        );
        if use_key == KeyUse::Prefix || use_key == KeyUse::PrefixCommand || use_key == KeyUse::Shortcut {
            self.reset();
            self.prefix = use_key == KeyUse::Prefix;
            if self.prefix
                && is_terminal(bundle.as_deref())
                && key.modifiers == K_CG_EVENT_FLAG_CONTROL
                && (code == KVK_ANSI_A || code == KVK_ANSI_B)
            {
                // Terminal protocols may otherwise receive Ctrl + a Cyrillic character.
                self.layouts.refresh();
                let source = self.layouts.source_id();
                if source.is_some()
                    && self.layouts.select_for_character('b' as u16)
                    && source != self.layouts.source_id()
                {
                    self.prefix_original = source;
                    self.prefix_latin = self.layouts.source_id();
                    self.prefix_owner = pid;
                    self.prefix_code = code;
                }
                let control: u16 = if code == KVK_ANSI_B { 2 } else { 1 };
                unsafe { CGEventKeyboardSetUnicodeString(event, 1, &control) };
            }
            self.last_key = now;
            return event;
        }
        let hotkey = use_key == KeyUse::Correction;
        if hotkey && self.shortcuts.conflict(key).is_some() {
            self.reset();
            return event;
        }

        self.layouts.refresh();
        let expected = if self.word.flipped() {
            self.starting_other.clone()
        } else {
            self.starting_source.clone()
        };
        let mut keyboard =
            unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYBOARD_TYPE) } as u32;
        if keyboard == 0 {
            // SAFETY: Carbon keyboard type query.
            keyboard = unsafe { LMGetKbdType() };
        }
        if let Some(pending) = self.pending_input_switch.take()
            && Some(pending) != self.layouts.other_id()
        {
            self.reset();
        }
        if expected.is_some() && (expected != self.layouts.source_id() || keyboard != self.keyboard) {
            if keyboard == self.keyboard && expected == self.layouts.other_id() {
                self.word.clear();
                self.last_changes.clear();
                self.starting_source = None;
                self.starting_other = None;
            } else {
                self.reset();
            }
            self.last_key = now;
        }
        if self.layouts.other_id().is_none() && !self.layouts.supports_current_language() {
            self.reset();
            return event;
        }

        if hotkey {
            if !self.last_changes.is_empty() {
                if self.rewrite_line(proxy, app_ptr, false, true).0 {
                    self.swallow_key_up = code as i32;
                    return std::ptr::null();
                }
                self.reset();
                return event;
            }
            let (handled, reserved) = if self.word.flipped() {
                (false, false)
            } else {
                self.rewrite_line(proxy, app_ptr, false, false)
            };
            if handled || (!reserved && self.rewrite(proxy, app_ptr, false)) {
                self.swallow_key_up = code as i32;
                return std::ptr::null();
            }
            self.reset();
            return event;
        }
        if code == KVK_SPACE && flags & K_CG_EVENT_FLAG_SHIFT == 0 {
            if self.recent.last() == Some(&(b' ' as u16)) {
                self.last_changes.clear();
            }
            let eligible = !self.recent.is_empty()
                && self.recent.last() != Some(&(b' ' as u16))
                && self.last_changes.is_empty()
                && !self.word.flipped();
            let phrase = eligible && self.rewrite_line(proxy, app_ptr, true, false).0;
            if !phrase {
                if eligible
                    && self.spelling_enabled
                    && !manual_by_default(bundle.as_deref())
                    && self.focus.as_ref().is_some_and(Focus::exposes_text)
                    && !secure_input()
                    && frontmost_pid() == pid
                {
                    self.language.observe(&self.recent, &self.words, &self.tools);
                }
                self.append_recent(b' ' as u16);
                self.word.space();
            }
            return if self.swallow_key_up == code as i32 {
                std::ptr::null()
            } else {
                event
            };
        }
        self.last_changes.clear();
        if code == KVK_DELETE && flags & K_CG_EVENT_FLAG_SHIFT == 0 {
            self.recent.pop();
            self.boundaries.truncate(self.recent.len());
            self.word.backspace();
            return event;
        }
        if code == KVK_RETURN
            || code == KVK_KEYPAD_ENTER
            || code == KVK_TAB
            || code == KVK_ESCAPE
            || code == KVK_FORWARD_DELETE
            || (KVK_HOME..=KVK_UP_ARROW).contains(&code)
        {
            self.reset();
            return event;
        }

        let original = self.layouts.character_for_key(code, flags, keyboard, false);
        let alternate = self.layouts.character_for_key(code, flags, keyboard, true);
        if self.word.starts_new_word() {
            let Ok(next) = Focus::checked_capture(pid, bundle.as_deref(), own_pid()) else {
                self.reset();
                return event;
            };
            // Earlier words stay as context unless the focus visibly moved.
            // Apps without an accessibility tree (Electron) never report a
            // focus; clicks, shortcuts and app switches reset the state there.
            let mut keep_field = false;
            if let (Some(stored), Some(captured)) = (&self.focus, &next)
                && !stored.matches(captured)
            {
                if stored.same_window_proxy(captured) {
                    keep_field = captured.window_only();
                } else {
                    self.recent.clear();
                    self.boundaries = Default::default();
                }
            }
            if next.is_some() && !keep_field {
                self.focus = next;
            }
            self.starting_source = self.layouts.source_id();
            self.starting_other = self.layouts.other_id();
            self.keyboard = keyboard;
        }
        // Keep the typed keys even when the focused element is not available
        // yet: the first word after an app switch often loses the AX race.
        self.append_recent(original);
        self.word.append(Key {
            code,
            flags: flags & CASE_FLAGS,
            original,
            alternate,
        });
        event
    }

    pub fn menu_needs_update(&mut self, menu: &AnyObject) {
        self.reset();
        self.layouts.refresh();
        unsafe {
            let _: () = msg_send![menu, removeAllItems];
        }
        let delegate = self.delegate.clone();
        let target = delegate.as_deref();
        let add = |title: &str, action: Option<&str>, key: &str| -> Retained<AnyObject> {
            let item = ui::menu_item(title, action, key);
            if let Some(target) = target {
                ui::set_target(&item, target);
            }
            ui::add_menu_item(menu, &item);
            item
        };
        add(&crate::app::version_label(), None, "");
        if !self.paused && secure_input() {
            add(SECURE_INPUT_STATUS, None, "");
        }
        if self.terminal_warning {
            add("Проверьте строку в терминале после прерванной замены", None, "");
        }
        let access = access_action(self.paused, unsafe { AXIsProcessTrusted() }, !self.tap.is_null());
        add(
            access.unwrap_or("Доступ и конфиденциальность…"),
            Some("requestAccess:"),
            "",
        );
        if self.layouts.other_id().is_none() {
            let _item = add(
                "Добавьте или выберите раскладки RU и EN",
                Some("openKeyboard:"),
                "",
            );
        }
        let shortcut_title = format!(
            "{}   Исправить слово / отменить",
            self.shortcuts.correction_name()
        );
        add(&shortcut_title, None, "");
        if self.shortcuts.conflict(self.shortcuts.correction).is_some() {
            let _item = add(
                "Конфликт сочетания — выбрать другое…",
                Some("recordCorrection:"),
                "",
            );
        }
        let keyboard = add("Клавиатура и tmux", None, "");
        let settings = ui::new_menu("Клавиатура и tmux");
        for (title, action) in [
            ("Сочетание для исправления…".to_string(), "recordCorrection:"),
            (
                format!("Префикс tmux…   {}", self.shortcuts.prefix_name()),
                "recordPrefix:",
            ),
            ("Команды tmux в русской раскладке…".to_string(), "showTmux:"),
        ] {
            let entry = ui::menu_item(&title, Some(action), "");
            if let Some(target) = target {
                ui::set_target(&entry, target);
            }
            ui::add_menu_item(&settings, &entry);
        }
        ui::attach_menu(&keyboard, &settings);
        let _item = add("Личный словарь…", Some("openGlossary:"), "");
        let spelling = add("Подбирать исправления опечаток", Some("toggleSpelling:"), "");
        let checked = if self.spelling_enabled {
            ui::CONTROL_STATE_ON
        } else {
            0
        };
        ui::set_state(&spelling, checked);
        let _item = add("Сбросить языковой баланс", Some("resetLanguage:"), "");
        let _item = add(
            if self.paused {
                "Возобновить"
            } else {
                "Приостановить"
            },
            Some("togglePause:"),
            "",
        );
        let login = add("Запускать при входе", Some("toggleLogin:"), "");
        let status = login_status();
        ui::set_state(&login, if status == 1 { ui::CONTROL_STATE_ON } else { 0 });
        if status == 2 {
            ui::set_title(&login, "Разрешить запуск при входе…");
        }
        ui::add_menu_item(menu, &ui::separator());
        let _item = add("Завершить MacSwitcher", Some("quit:"), "");
    }

    pub fn reset_language(&mut self) {
        self.language = Default::default();
        self.saved_balance = 0;
        objc2_foundation::NSUserDefaults::standardUserDefaults()
            .removeObjectForKey(&ns_str("languageBalance"));
    }

    pub fn toggle_spelling(&mut self) {
        self.spelling_enabled = !self.spelling_enabled;
        let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
        defaults.setBool_forKey(!self.spelling_enabled, &ns_str("disableSpellingSuggestions"));
        self.reset();
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
        defaults.setBool_forKey(self.paused, &ns_str("paused"));
        self.reset();
        self.swallow_key_up = -1;
        if !self.tap.is_null() {
            unsafe { CGEventTapEnable(self.tap, !self.paused) };
        }
        update_status_timer(&mut self.timer, self.paused);
        self.tick();
    }

    pub fn activated(&mut self) {
        self.reset();
    }

    pub fn layouts_changed(&mut self) {
        self.layouts.invalidate();
        self.reset();
    }

    pub fn will_terminate(&mut self) {
        self.cancel_terminal();
        self.restore_prefix_layout();
        self.restore_clipboard();
        update_status_timer(&mut self.timer, true);
        if !self.tap_source.is_null() {
            unsafe { CFRunLoopSourceInvalidate(self.tap_source) };
            cf_release(self.tap_source);
            self.tap_source = std::ptr::null();
        }
        if !self.tap.is_null() {
            unsafe { CFMachPortInvalidate(self.tap) };
            cf_release(self.tap);
            self.tap = std::ptr::null();
        }
    }
}

fn open_url(url: &str) {
    unsafe {
        let ns_url: *mut AnyObject = msg_send![class!(NSURL), URLWithString: &*ns_str(url)];
        if ns_url.is_null() {
            return;
        }
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let _: () = msg_send![workspace, openURL: ns_url];
    }
}

pub fn open_keyboard_settings() {
    open_url("x-apple.systempreferences:com.apple.Keyboard-Settings.extension");
}

fn app_service() -> Option<*mut AnyObject> {
    let class = objc2::runtime::AnyClass::get(c"SMAppService")?;
    unsafe {
        let service: *mut AnyObject = msg_send![class, mainAppService];
        (!service.is_null()).then_some(service)
    }
}

pub fn login_status() -> isize {
    let Some(service) = app_service() else {
        return 0;
    };
    unsafe { msg_send![service, status] }
}

pub fn toggle_login() {
    let Some(service) = app_service() else {
        return;
    };
    unsafe {
        let status: isize = msg_send![service, status];
        if status == 2 {
            let _: () = msg_send![class!(SMAppService), openSystemSettingsLoginItems];
            return;
        }
        let mut error: *mut AnyObject = std::ptr::null_mut();
        if status == 1 {
            let _: bool = msg_send![service, unregisterAndReturnError: &mut error];
        } else {
            let _: bool = msg_send![service, registerAndReturnError: &mut error];
        }
        if !error.is_null() {
            let message: *mut objc2_foundation::NSString = msg_send![error, localizedDescription];
            if !message.is_null() {
                ui::message("Запуск при входе", &(*message).to_string());
            }
        } else {
            let status: isize = msg_send![service, status];
            if status == 2 {
                let _: () = msg_send![class!(SMAppService), openSystemSettingsLoginItems];
            }
        }
    }
}

pub fn show_tmux_help() {
    let alert = ui::new_alert();
    ui::set_message(
        &alert,
        "Команды tmux в русской раскладке",
        "«Включить сейчас» подключает работающий локальный tmux 3.4+. Для следующих запусков добавьте строку в конец конфигурации tmux.",
    );
    let path = crate::app::state::resource_file(bundle_ptr(), "tmux-ru", "sh").unwrap_or_default();
    let path = path.replace('\'', "'\\''").replace('#', "##");
    let command = format!("sh '{path}' #{{q:socket_path}}");
    let command = command
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$");
    let line = format!("run-shell \"{command}\"");
    let field = ui::wrapping_label(&line);
    ui::set_frame(&field, ui::rect(0.0, 0.0, 400.0, 55.0));
    unsafe {
        let _: () = msg_send![&*alert, setAccessoryView: &*field];
        let _: () = msg_send![&*field, setSelectable: true];
    }
    ui::add_button(&alert, "Включить сейчас");
    ui::add_button(&alert, "Скопировать строку");
    ui::add_button(&alert, "Закрыть");
    let response = ui::run_alert(&alert);
    if response == ui::ALERT_FIRST_BUTTON {
        let script = crate::app::state::resource_file(bundle_ptr(), "tmux-ru", "sh").unwrap_or_default();
        let status = std::process::Command::new("/bin/sh").arg(script).status();
        match status {
            Ok(status) if status.success() => ui::message(
                "Команды tmux включены",
                "Нажмите Ctrl+B, отпустите и нажмите W/Ц. Откроется дерево окон.",
            ),
            _ => ui::message(
                "Сервер tmux не найден или недоступен",
                "Запустите внутри нужного tmux: sh /Applications/MacSwitcher.app/Contents/Resources/tmux-ru.sh",
            ),
        }
    } else if response == ui::ALERT_SECOND_BUTTON {
        unsafe {
            let pasteboard: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            let _: isize = msg_send![pasteboard, clearContents];
            let _: bool = msg_send![
                pasteboard,
                setString: &*ns_str(&line),
                forType: &*ns_str("public.utf8-plain-text")
            ];
        }
    }
}

pub fn bundle_ptr() -> *mut AnyObject {
    unsafe { msg_send![class!(NSBundle), mainBundle] }
}

unsafe fn number_with_bool(value: bool) -> *mut AnyObject {
    objc2::msg_send![class!(NSNumber), numberWithBool: value]
}

unsafe fn dictionary_with_object(value: *mut AnyObject, key: CFStringRef) -> CFDictionaryRef {
    let dictionary: Retained<objc2_foundation::NSMutableDictionary<objc2_foundation::NSString, AnyObject>> =
        objc2_foundation::NSMutableDictionary::new();
    unsafe {
        let key = &*(key as *const objc2_foundation::NSString);
        let _: () = objc2::msg_send![&*dictionary, setObject: &*value, forKey: key];
        Retained::into_raw(dictionary) as CFDictionaryRef
    }
}
