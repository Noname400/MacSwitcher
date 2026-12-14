use macswitcher_core::text::Text;

pub fn t(value: &str) -> Text {
    value.encode_utf16().collect()
}

pub fn resources() -> macswitcher_core::vocabulary::WordLists {
    macswitcher_core::vocabulary::WordLists::load(|name, ext| {
        std::fs::read_to_string(format!("Resources/{name}.{ext}")).ok()
    })
    .expect("bundled lexicons")
}
