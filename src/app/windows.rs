//! AppKit window for editing explicit replacements.
use crate::app::platform::*;
use crate::app::state::{App, GlossaryWindow, text_from_str, with_app};
use crate::app::ui;
use macswitcher_core::phrase::{Glossary, glossary_key, valid_glossary_target};
use macswitcher_core::text::Text;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::NSMutableDictionary;

const SOURCE_COLUMN: &str = "from";
const REPLACEMENT_COLUMN: &str = "to";

pub fn open_glossary(delegate: &AnyObject) {
    if with_app(|state| state.glossary_window.table.is_some()) != Some(false) {
        return;
    }
    let alert = ui::new_alert();
    ui::set_message(
        &alert,
        "Личный словарь",
        "Замена срабатывает по пробелу или по сочетанию для исправления.",
    );
    let view = ui::plain_view(ui::rect(0.0, 0.0, 480.0, 250.0));
    let scroll = ui::scroll_view(ui::rect(0.0, 42.0, 480.0, 208.0));
    unsafe {
        let _: () = msg_send![&*scroll, setHasVerticalScroller: true];
        let _: () = msg_send![&*scroll, setBorderType: 2usize];
    }
    let content: *mut AnyObject = unsafe { msg_send![&*scroll, contentView] };
    let bounds: objc2_foundation::NSRect = unsafe { msg_send![content, bounds] };
    let table = ui::table_view(bounds);
    ui::add_subview(&view, &scroll);
    let from = ui::table_column(SOURCE_COLUMN, "Исходный текст", 223.0);
    let to = ui::table_column(REPLACEMENT_COLUMN, "Замена", 223.0);
    unsafe {
        let _: () = msg_send![&*table, addTableColumn: &*from];
        let _: () = msg_send![&*table, addTableColumn: &*to];
        let _: () = msg_send![&*table, setDataSource: delegate];
        let _: () = msg_send![&*table, setDelegate: delegate];
        let _: () = msg_send![&*table, setTarget: delegate];
        let _: () = msg_send![&*table, setDoubleAction: crate::app::ui::selector("edit:")];
        let _: () = msg_send![&*table, setUsesAlternatingRowBackgroundColors: true];
        let _: () = msg_send![&*scroll, setDocumentView: &*table];
    }
    let add = ui::button("Добавить…", delegate, "add:");
    let edit = ui::button("Изменить…", delegate, "edit:");
    let remove = ui::button("Удалить", delegate, "remove:");
    let mut x = 0.0;
    for button in [&add, &edit, &remove] {
        ui::size_to_fit(button);
        ui::set_origin(button, x, 4.0);
        ui::add_subview(&view, button);
        x = ui::frame(button).origin.x + ui::frame(button).size.width + 8.0;
    }
    unsafe {
        let _: () = msg_send![&*alert, setAccessoryView: &*view];
    }
    ui::add_button(&alert, "Готово");
    with_app(|state| {
        state.glossary_window.table = Some(table);
        state.glossary_window.edit = Some(edit);
        state.glossary_window.remove = Some(remove);
    });
    glossary_reload(None);
    ui::activate_ignoring_other_apps();
    ui::run_alert(&alert);
    with_app(|state| state.glossary_window = Default::default());
}

impl App {
    fn glossary_save(&mut self) {
        self.personal_words = macswitcher_core::phrase::glossary_words(&self.glossary);
        let dictionary: objc2::rc::Retained<
            objc2_foundation::NSMutableDictionary<objc2_foundation::NSString, AnyObject>,
        > = NSMutableDictionary::new();
        for (key, value) in &self.glossary {
            unsafe {
                let _: () = msg_send![
                    &*dictionary,
                    setObject: &*ns_str(&String::from_utf16_lossy(value)),
                    forKey: &*ns_str(&String::from_utf16_lossy(key))
                ];
            }
        }
        let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
        unsafe {
            let _: () = msg_send![
                &*defaults,
                setObject: &*dictionary,
                forKey: &*ns_str("personalDictionary")
            ];
        }
    }

    pub fn glossary_selected(&self) -> Option<Text> {
        let table = self.glossary_window.table.as_ref()?;
        let row: isize = unsafe { msg_send![&**table, selectedRow] };
        if row < 0 {
            return None;
        }
        self.glossary_window.keys.get(row as usize).cloned()
    }

    pub fn glossary_rows(&self) -> isize {
        self.glossary_window.table.is_some() as isize * self.glossary_window.keys.len() as isize
    }
}

impl GlossaryWindow {
    pub fn cell_value(&self, glossary: &Glossary, column: Option<&str>, row: isize) -> String {
        let Some(key) = self.keys.get(row as usize) else {
            return String::new();
        };
        match column {
            Some(SOURCE_COLUMN) => String::from_utf16_lossy(key),
            Some(REPLACEMENT_COLUMN) => glossary
                .get(key)
                .map(|value| String::from_utf16_lossy(value))
                .unwrap_or_default(),
            _ => String::new(),
        }
    }
}

fn glossary_reload(selecting: Option<&[u16]>) {
    let Some((table, row)) = with_app(|state| {
        let table = state.glossary_window.table.clone()?;
        state.glossary_window.keys = state.glossary.keys().cloned().collect();
        let row = selecting.and_then(|key| state.glossary_window.keys.iter().position(|value| *value == key));
        Some((table, row))
    })
    .flatten() else {
        return;
    };
    unsafe {
        let _: () = msg_send![&*table, reloadData];
        if let Some(row) = row {
            let index: *mut AnyObject = msg_send![class!(NSIndexSet), indexSetWithIndex: row];
            let _: () = msg_send![&*table, selectRowIndexes: index, byExtendingSelection: false];
            let _: () = msg_send![&*table, scrollRowToVisible: row as isize];
        } else {
            let _: () = msg_send![&*table, deselectAll: std::ptr::null::<AnyObject>()];
        }
    }
    glossary_selection_changed();
}

pub fn glossary_selection_changed() {
    let Some((table, edit, remove)) = with_app(|state| {
        let window = &state.glossary_window;
        Some((
            window.table.clone()?,
            window.edit.clone()?,
            window.remove.clone()?,
        ))
    })
    .flatten() else {
        return;
    };
    let selected: isize = unsafe { msg_send![&*table, selectedRow] };
    unsafe {
        let _: () = msg_send![&*edit, setEnabled: selected >= 0];
        let _: () = msg_send![&*remove, setEnabled: selected >= 0];
    }
}

pub fn glossary_edit(previous: Option<Text>) {
    let alert = ui::new_alert();
    let title = if previous.is_some() {
        "Изменить замену"
    } else {
        "Добавить замену"
    };
    ui::set_message(&alert, title, "");
    let form = ui::plain_view(ui::rect(0.0, 0.0, 410.0, 122.0));
    let from = ui::text_field(ui::rect(0.0, 75.0, 410.0, 25.0));
    let to = ui::text_field(ui::rect(0.0, 15.0, 410.0, 25.0));
    let from_label = ui::label("Исходное слово или фраза");
    let to_label = ui::label("Замена");
    ui::set_frame(&from_label, ui::rect(0.0, 102.0, 410.0, 18.0));
    ui::set_frame(&to_label, ui::rect(0.0, 42.0, 410.0, 18.0));
    ui::set_placeholder(&from, "сделать коммит");
    ui::set_placeholder(&to, "git commit");
    ui::set_accessibility_label(&from, "Исходное слово или фраза");
    ui::set_accessibility_label(&to, "Замена");
    if let Some(previous) = &previous {
        ui::set_string_value(&from, &String::from_utf16_lossy(previous));
        if let Some(value) = with_app(|state| state.glossary.get(previous).cloned()).flatten() {
            ui::set_string_value(&to, &String::from_utf16_lossy(&value));
        }
    }
    for view in [&from_label, &from, &to_label, &to] {
        ui::add_subview(&form, view);
    }
    unsafe {
        let _: () = msg_send![&*alert, setAccessoryView: &*form];
    }
    ui::add_button(&alert, "Сохранить");
    add_cancel_button(&alert);
    let window: *mut AnyObject = unsafe { msg_send![&*alert, window] };
    unsafe {
        let _: () = msg_send![window, setInitialFirstResponder: &*from];
        let _: () = msg_send![&*from, setNextKeyView: &*to];
    }
    while ui::run_alert(&alert) == ui::ALERT_FIRST_BUTTON {
        let key = glossary_key(&text_from_str(&ui::string_value(&from)));
        let target_value = ui::string_value(&to);
        let target = text_from_str(target_value.trim());
        let (field, error) = if key.is_empty() {
            (
                &from,
                "Введите исходное слово или фразу до 256 символов. Допустимы русские и английские буквы, цифры, пробелы и дефисы.",
            )
        } else if !valid_glossary_target(&target) {
            (
                &to,
                "Введите замену одной строкой до 256 символов. Можно использовать буквы, пробелы, цифры и знаки.",
            )
        } else {
            let saved = with_app(|state| {
                if state.glossary.contains_key(&key)
                    && previous.as_ref().is_none_or(|previous| *previous != key)
                {
                    return false;
                }
                if let Some(previous) = &previous {
                    state.glossary.remove(previous);
                }
                state.glossary.insert(key.clone(), target);
                state.glossary_save();
                true
            });
            if saved == Some(true) {
                glossary_reload(Some(&key));
                return;
            }
            (
                &from,
                "Эта фраза уже есть в словаре. Введите другую фразу или измените существующую запись в списке.",
            )
        };
        ui::set_message(&alert, title, error);
        unsafe {
            let _: () = msg_send![window, setInitialFirstResponder: &**field];
            let _: bool = msg_send![window, makeFirstResponder: &**field];
            for input in [&from, &to] {
                let help = if std::ptr::eq(input, field) { error } else { "" };
                let _: () = msg_send![&**input, setAccessibilityHelp: &*ns_str(help)];
            }
        }
    }
}

fn add_cancel_button(alert: &AnyObject) {
    let cancel = ui::add_button(alert, "Отмена");
    unsafe {
        let _: () = msg_send![&*cancel, setKeyEquivalent: &*ns_str("\x1b")];
        let _: () = msg_send![&*cancel, setKeyEquivalentModifierMask: 0usize];
    }
}

fn remove_confirmed(entries: &mut Glossary, key: &[u16], value: &[u16], response: isize) -> bool {
    if response != ui::ALERT_SECOND_BUTTON || entries.get(key).map(Vec::as_slice) != Some(value) {
        return false;
    }
    entries.remove(key).is_some()
}

pub fn glossary_remove() {
    let Some((key, value)) = with_app(|state| {
        let key = state.glossary_selected()?;
        let value = state.glossary.get(&key)?.clone();
        Some((key, value))
    })
    .flatten() else {
        return;
    };

    // The modal loop can re-enter AppKit delegates; don't hold App across it.
    let alert = ui::new_alert();
    ui::set_message(
        &alert,
        "Удалить замену из личного словаря?",
        &format!(
            "«{}» → «{}»\nУдаление нельзя отменить.",
            String::from_utf16_lossy(&key),
            String::from_utf16_lossy(&value)
        ),
    );
    add_cancel_button(&alert);
    let delete = ui::add_button(&alert, "Удалить");
    unsafe {
        let _: () = msg_send![&*delete, setHasDestructiveAction: true];
        let _: () = msg_send![&*delete, setKeyEquivalent: &*ns_str("")];
    }
    let response = ui::run_alert(&alert);
    let removed = with_app(|state| {
        if !remove_confirmed(&mut state.glossary, &key, &value, response) {
            return false;
        }
        state.glossary_save();
        true
    });
    if removed == Some(true) {
        glossary_reload(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletion_requires_explicit_confirmation_of_the_unchanged_entry() {
        let key = text_from_str("комит");
        let value = text_from_str("commit");
        let other = text_from_str("коммит");
        let mut entries = Glossary::from([(key.clone(), value.clone()), (other.clone(), value.clone())]);
        let original = entries.clone();
        for response in [ui::ALERT_FIRST_BUTTON, -1001, 0] {
            assert!(!remove_confirmed(&mut entries, &key, &value, response));
            assert_eq!(entries, original);
        }
        let delete = ui::ALERT_SECOND_BUTTON;
        assert!(!remove_confirmed(
            &mut entries,
            &key,
            &text_from_str("old"),
            delete
        ));
        assert_eq!(entries, original);
        assert!(remove_confirmed(&mut entries, &key, &value, delete));
        assert_eq!(entries, Glossary::from([(other, value)]));
    }

    #[test]
    fn source_cells_distinguish_entries_with_the_same_replacement() {
        let entries = Glossary::from([
            (text_from_str("комит"), text_from_str("commit")),
            (text_from_str("коммит"), text_from_str("commit")),
        ]);
        let window = GlossaryWindow {
            keys: entries.keys().cloned().collect(),
            ..Default::default()
        };
        for (row, source) in [(0, "комит"), (1, "коммит")] {
            assert_eq!(window.cell_value(&entries, Some("from"), row), source);
            assert_eq!(window.cell_value(&entries, Some("to"), row), "commit");
        }
        assert_eq!(window.cell_value(&entries, None, 0), "");
        assert_eq!(window.cell_value(&entries, Some("unknown"), 0), "");
        assert_eq!(window.cell_value(&entries, Some("from"), -1), "");
        assert_eq!(window.cell_value(&entries, Some("to"), 2), "");
    }
}
