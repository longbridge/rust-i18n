use std::{borrow::Cow, collections::HashMap};

struct TestBackend {
    trs: HashMap<String, String>,
}

impl TestBackend {
    fn new() -> Self {
        let mut trs = HashMap::new();
        trs.insert("foo".into(), "pt-fake.foo".to_string());
        Self { trs }
    }
}

impl rust_i18n::Backend for TestBackend {
    fn available_locales(&self) -> Vec<Cow<'_, str>> {
        vec![Cow::from("pt"), Cow::from("en")]
    }

    fn translate(&self, locale: &str, key: &str) -> Option<Cow<'_, str>> {
        if locale == "pt" {
            return self.trs.get(key).map(|v| Cow::from(v.as_str()));
        }
        None
    }

    fn messages_for_locale(&self, locale: &str) -> Option<Vec<(Cow<'_, str>, Cow<'_, str>)>> {
        if locale == "pt" {
            Some(
                self.trs
                    .iter()
                    .map(|(k, v)| (Cow::from(k.as_str()), Cow::from(v.as_str())))
                    .collect(),
            )
        } else {
            None
        }
    }
}

rust_i18n::i18n!(
    "./tests/locales",
    fallback = "en",
    backend = TestBackend::new()
);

#[cfg(test)]
mod tests {
    use std::fmt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rust_i18n::t;
    use rust_i18n_support::load_locales;

    #[test]
    fn test_locale_files_in_dep_info() {
        let dep_info = std::env::current_exe().unwrap().with_extension("d");
        let deps = std::fs::read_to_string(dep_info).unwrap();
        for file in ["en.json", "en.yml", "test-toml.en.toml", "user.en.yaml"] {
            assert!(deps.contains(file), "{file} is missing from rustc dep-info");
        }
    }

    mod test0 {
        rust_i18n::i18n!("./tests/locales");
    }

    mod test1 {
        rust_i18n::i18n!("./tests/locales", fallback = "en");

        #[test]
        fn test_fallback() {
            assert_eq!(
                crate::tests::test1::_rust_i18n_translate("en", "missing.default"),
                "This is missing key fallbacked to en."
            );
        }
    }

    mod test2 {
        rust_i18n::i18n!("./tests/locales", fallback = "zh-CN");

        #[test]
        fn test_fallback() {
            assert_eq!(
                crate::tests::test2::_rust_i18n_translate("en", "fallback_to_cn"),
                "这是一个中文的翻译。"
            );
        }
    }

    mod test3 {
        rust_i18n::i18n!(fallback = "foo");
    }

    mod test4 {
        rust_i18n::i18n!("./tests/locales", fallback = ["zh", "en"]);

        #[test]
        fn test_fallback() {
            assert_eq!(
                crate::tests::test4::_rust_i18n_translate("zh-CN", "messages.zero"),
                "你没有消息。"
            );
            assert_eq!(
                crate::tests::test4::_rust_i18n_translate("zh-CN", "messages.one"),
                "You have one message."
            );
        }
    }

    mod test5 {
        rust_i18n::i18n!();
    }

    #[test]
    fn check_test_environment() {
        assert_eq!(
            std::env::var("RUST_TEST_THREADS").unwrap_or_else(|_| "0".to_string()),
            "1",
            "The tests assume that they are run in single-threaded environment because \
            setting the locale is a global state. If using cargo version prior to 1.56, \
            You should set RUST_TEST_THREADS instead of running with --test-threads."
        );
    }

    #[test]
    fn test_load() {
        assert!(load_locales("./tests/locales", |_| false).contains_key("en"));
    }

    #[test]
    fn generated_lookup_matches_backend_for_direct_hits_and_misses() {
        for (locale, key) in [
            ("en", "hello"),
            ("zh-CN", "messages.hello"),
            ("zh", "messages.hello"),
            ("en", "missing.key"),
            ("日本語", "hello"),
        ] {
            assert_eq!(
                test0::_rust_i18n_try_translate(locale, key),
                test0::_rust_i18n_backend().translate(locale, key),
                "locale={locale:?}, key={key:?}"
            );
        }
    }

    #[test]
    fn generated_lookup_preserves_parent_and_configured_fallbacks() {
        assert_eq!(
            test0::_rust_i18n_try_translate("zh-CN", "missing.lookup-fallback"),
            test0::_rust_i18n_backend().translate("zh", "missing.lookup-fallback")
        );
        assert_eq!(
            test1::_rust_i18n_try_translate("unknown", "hello"),
            test1::_rust_i18n_backend().translate("en", "hello")
        );
        assert_eq!(
            test1::_rust_i18n_try_translate("unknown", "missing.key"),
            None
        );
    }

    #[test]
    fn literal_and_dynamic_arguments_keep_their_formatting() {
        let message = String::from("dynamic");
        assert_eq!(
            t!(
                "a.very.nested.message",
                locale = "en",
                name = "literal",
                msg = &message
            ),
            "Hello, literal. Your message is: dynamic"
        );
        assert_eq!(
            t!("messages.hello", locale = "en", name = "X":{:>5}),
            "Hello,     X!"
        );
    }

    #[test]
    fn custom_display_is_formatted_even_when_placeholder_is_unused() {
        struct CountDisplay<'a>(&'a AtomicUsize);

        impl fmt::Display for CountDisplay<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fetch_add(1, Ordering::Relaxed);
                f.write_str("formatted")
            }
        }

        let count = AtomicUsize::new(0);
        assert_eq!(
            t!(
                "messages.hello",
                locale = "en",
                name = "Jason",
                unused = CountDisplay(&count)
            ),
            "Hello, Jason!"
        );
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn test_translate() {
        assert_eq!(
            crate::_rust_i18n_translate("en", "hello"),
            "Bar - Hello, World!"
        );
    }

    #[test]
    fn test_available_locales() {
        assert_eq!(
            rust_i18n::available_locales!(),
            &["de", "en", "fr", "ja", "ko", "pt", "ru", "vi", "zh", "zh-CN"]
        );
    }

    #[test]
    fn test_t() {
        rust_i18n::set_locale("en");
        assert_eq!(t!("hello"), "Bar - Hello, World!");

        // Vars
        assert_eq!(
            t!("a.very.nested.message"),
            "Hello, %{name}. Your message is: %{msg}"
        );
        assert_eq!(
            t!("a.very.nested.message", name = "Jason"),
            "Hello, Jason. Your message is: %{msg}"
        );
        assert_eq!(
            t!("a.very.nested.message", name = "Jason", msg = "Bla bla"),
            "Hello, Jason. Your message is: Bla bla"
        );

        rust_i18n::set_locale("zh-CN");
        assert_eq!(t!("messages.hello", name = "world"), "你好，world！");

        rust_i18n::set_locale("en");
        assert_eq!(t!("messages.hello", name = "world"), "Hello, world!");
    }

    #[test]
    fn test_t_with_tt_val() {
        rust_i18n::set_locale("en");

        assert_eq!(t!("messages.other", count = 100), "You have 100 messages.");
        assert_eq!(
            t!("messages.other", count = 1.01),
            "You have 1.01 messages."
        );
        assert_eq!(t!("messages.other", count = 1 + 2), "You have 3 messages.");

        // Test end with a comma
        assert_eq!(
            t!("messages.other", locale = "zh-CN", count = 1 + 2,),
            "你收到了 3 条新消息。"
        );

        let a = 100;
        assert_eq!(t!("messages.other", count = a / 2), "You have 50 messages.");
    }

    #[test]
    fn test_t_with_locale_and_args() {
        rust_i18n::set_locale("en");

        assert_eq!(t!("hello", locale = "zh-CN"), "Bar - 你好世界！");
        assert_eq!(t!("hello", locale = "en"), "Bar - Hello, World!");

        assert_eq!(t!("messages.hello", name = "Jason"), "Hello, Jason!");
        assert_eq!(
            t!("messages.hello", locale = "en", name = "Jason"),
            "Hello, Jason!"
        );
        // Invalid locale position, will ignore
        assert_eq!(
            t!("messages.hello", name = "Jason", locale = "en"),
            "Hello, Jason!"
        );
        assert_eq!(
            t!("messages.hello", locale = "zh-CN", name = "Jason"),
            "你好，Jason！"
        );
    }

    #[test]
    fn test_t_with_hash_args() {
        rust_i18n::set_locale("en");

        // Hash args
        assert_eq!(t!("messages.hello", name => "Jason"), "Hello, Jason!");
        assert_eq!(t!("messages.hello", "name" => "Jason"), "Hello, Jason!");
        assert_eq!(
            t!("messages.hello", locale = "zh-CN", "name" => "Jason"),
            "你好，Jason！"
        );
    }

    #[test]
    fn test_with_merge_file() {
        rust_i18n::set_locale("en");
        assert_eq!(t!("user.title"), "User Title");
        assert_eq!(t!("messages.user.title"), "Message User Title");
    }

    #[test]
    fn test_support_expr() {
        rust_i18n::set_locale("en");
        let name = "Jason Lee";
        let locale = "en";

        let key = "messages.hello";

        let dyn_key = format!("messages.{}", "hello");
        assert_eq!(t!(&dyn_key, name = name), "Hello, Jason Lee!");
        assert_eq!(t!(key, name = name), "Hello, Jason Lee!");

        assert_eq!(t!("messages.hello", name = name), "Hello, Jason Lee!");
        assert_eq!(
            t!("messages.hello", name = &format!("this is {name}")),
            "Hello, this is Jason Lee!"
        );

        assert_eq!(t!("messages.hello", locale = locale), "Hello, %{name}!");

        assert_eq!(
            t!("messages.hello", locale = locale, name = name),
            "Hello, Jason Lee!"
        );
    }

    #[test]
    fn test_fallback_missing_locale() {
        assert_eq!(
            t!("missing.default", locale = "zh-CN"),
            "This is missing key fallbacked to en."
        );
        assert_eq!(
            t!("missing.default", locale = "foo"),
            "This is missing key fallbacked to en."
        );
    }

    #[test]
    fn test_multiple_formats() {
        // Test from JSON
        assert_eq!(t!("json-key", locale = "en"), "This is from test.json");
        assert_eq!(
            t!("custom.json-key", locale = "en"),
            "This is from nested merged from test.json"
        );

        // Test from TOML
        assert_eq!(t!("toml-key", locale = "en"), "This is a toml key");
        assert_eq!(
            t!("custom.toml-key", locale = "en"),
            "This is a toml key under the custom"
        );
        assert_eq!(
            t!("custom.foo.toml-key", locale = "en"),
            "This is a toml key under the custom.foo"
        );
    }

    #[test]
    fn test_extend_backend() {
        assert_eq!(t!("foo", locale = "pt"), "pt-fake.foo")
    }

    #[test]
    fn test_nested_locale_texts() {
        assert_eq!(t!("nested_locale_test", locale = "en"), "Hello test");
        assert_eq!(t!("nested_locale_test", locale = "zh-CN"), "你好 test");
        assert_eq!(t!("nested_locale_test", locale = "ja"), "こんにちは test");

        assert_eq!(t!("nested_locale_test.hello", locale = "en"), "Hello test2");
        assert_eq!(
            t!("nested_locale_test.hello", locale = "zh-CN"),
            "你好 test2"
        );
        assert_eq!(
            t!("nested_locale_test.hello", locale = "ja"),
            "こんにちは test2"
        );

        assert_eq!(
            t!("nested_locale_test.hello.world", locale = "en"),
            "Hello test3"
        );
        assert_eq!(
            t!("nested_locale_test.hello.world", locale = "zh-CN"),
            "你好 test3"
        );
        assert_eq!(
            t!("nested_locale_test.hello.world", locale = "ja"),
            "こんにちは test3"
        );
    }

    #[test]
    fn test_lookup_fallback() {
        assert_eq!(
            t!("missing.lookup-fallback", locale = "zh-CN"),
            "在 zh-XXX 中缺失的的翻译。"
        );
        assert_eq!(
            t!("missing.default", locale = "zh-CN", fallback = "en"),
            "This is missing key fallbacked to en."
        );
    }

    // https://github.com/longbridge/rust-i18n/issues/87
    #[test]
    fn test_set_locale_on_initialize() {
        rust_i18n::set_locale("zh-CN");
        for _ in 0..5 {
            assert_eq!(t!("hello"), "Bar - 你好世界！");
        }
    }
}
