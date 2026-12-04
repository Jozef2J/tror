use std::collections::HashMap;
use std::sync::OnceLock;

mod en;

pub use tror_ui::lang::{english, set_english, system_english};

static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();

macro_rules! tr {
    ($ru:expr) => {
        $crate::i18n::t($ru)
    };
}

macro_rules! tf {
    ($ru:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::english() {
            format!($en $(, $arg)*)
        } else {
            format!($ru $(, $arg)*)
        }
    };
}

pub fn t(ru: &'static str) -> &'static str {
    if !english() {
        return ru;
    }
    TABLE
        .get_or_init(|| en::EN.iter().copied().collect())
        .get(ru)
        .copied()
        .unwrap_or(ru)
}
