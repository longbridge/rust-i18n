//! A backend set at run time: ahead of the built-in translations, with the built-in ones as the
//! fallback, its locales available, and set only once.

use std::borrow::Cow;
use std::collections::HashMap;

use rust_i18n::{t, Backend, SimpleBackend};

rust_i18n::i18n!("./tests/locales", fallback = "en");

fn runtime_backend() -> SimpleBackend {
    let mut backend = SimpleBackend::new();
    backend.add_translations(
        "tlh".into(),
        HashMap::from([(Cow::Borrowed("hello"), Cow::Owned("Bonjour".to_owned()))]),
    );
    backend.add_translations(
        "en".into(),
        HashMap::from([(
            Cow::Borrowed("hello"),
            Cow::Owned("Hello from run time".to_owned()),
        )]),
    );
    backend
}

#[test]
fn runtime_backend_comes_first_and_falls_back_to_the_built_in() {
    let built_in = t!("hello", locale = "en").into_owned();
    assert!(!rust_i18n::available_locales!()
        .iter()
        .any(|locale| locale == "tlh"));

    assert!(rust_i18n::set_backend!(runtime_backend()).is_ok());

    assert_eq!(t!("hello", locale = "tlh"), "Bonjour");
    assert_eq!(t!("hello", locale = "en"), "Hello from run time");
    assert_ne!(built_in, "Hello from run time");
    // A key the run-time backend lacks is the built-in one.
    assert_eq!(
        t!("messages.hello", locale = "tlh", name = "X"),
        t!("messages.hello", locale = "en", name = "X")
    );
    assert!(rust_i18n::available_locales!()
        .iter()
        .any(|locale| locale == "tlh"));

    // Only once: the second one is given back.
    let second: &'static dyn Backend = Box::leak(Box::new(SimpleBackend::new()));
    assert!(rust_i18n::set_backend!(ref second).is_err());
    assert_eq!(t!("hello", locale = "tlh"), "Bonjour");
}

#[test]
fn simple_backend_lends_its_texts() {
    let backend = runtime_backend();
    assert!(matches!(
        backend.translate("tlh", "hello"),
        Some(Cow::Borrowed("Bonjour"))
    ));
}
