//! Find translations that the source code no longer uses.

use crate::extractor::Results;
use anyhow::{anyhow, Error};
use proc_macro2::{TokenStream, TokenTree};
use rust_i18n_support::{I18nConfig, MinifyKey};
use serde::de::{Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess};
use std::cell::Cell;
use std::collections::HashSet;
use std::fmt;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// A translation key in a locale file that the source code does not use.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StaleKey {
    pub file: PathBuf,
    pub line: usize,
    pub key: String,
}

impl fmt::Display for StaleKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}     {}", self.file.display(), self.line, self.key)
    }
}

/// Add the key of every string literal in `source` to `keys`.
///
/// [`extract`](crate::extractor::extract) only sees `t!("key")`. A key can also reach `t!` through
/// `tkv!`, a constant or a table, so any string literal equal to a key counts as a use of it.
pub fn collect_literal_keys(
    keys: &mut HashSet<String>,
    source: &str,
    cfg: &I18nConfig,
) -> Result<(), Error> {
    let stream = source
        .parse::<TokenStream>()
        .map_err(|err| anyhow!("Failed to parse source: {err}"))?;
    collect_from_stream(keys, stream, cfg);
    Ok(())
}

fn collect_from_stream(keys: &mut HashSet<String>, stream: TokenStream, cfg: &I18nConfig) {
    for token in stream {
        match token {
            TokenTree::Group(group) => {
                // `/// text` is `#[doc = " text"]` here, it is not a use of the key `text`.
                let first = group.stream().into_iter().next();
                if !matches!(first, Some(TokenTree::Ident(ident)) if ident == "doc") {
                    collect_from_stream(keys, group.stream(), cfg);
                }
            }
            TokenTree::Literal(literal) => {
                let Ok(text) = syn::parse_str::<syn::LitStr>(&literal.to_string()) else {
                    continue;
                };
                let text = text.value();
                if cfg.minify_key {
                    let key = text.minify_key(
                        cfg.minify_key_len,
                        &cfg.minify_key_prefix,
                        cfg.minify_key_thresh,
                    );
                    keys.insert(key.into_owned());
                } else {
                    // `extract` collapses whitespace in the same way.
                    keys.insert(text.split_whitespace().collect::<Vec<_>>().join(" "));
                }
                keys.insert(text);
            }
            _ => {}
        }
    }
}

/// Find the keys below `locales_path` that are in neither `messages` nor `literal_keys`, ordered by
/// file and line.
pub fn find_stale_keys<P: AsRef<Path>>(
    locales_path: P,
    messages: &Results,
    literal_keys: &HashSet<String>,
) -> Result<Vec<StaleKey>, Error> {
    let mut stale = vec![];

    let walker = ignore::WalkBuilder::new(locales_path)
        .standard_filters(false)
        .build();
    for entry in walker {
        let Ok(entry) = entry else {
            // No locales directory: nothing can be stale.
            continue;
        };
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        // `TODO.yml` is written by `generate`, it is not a source of translations.
        if !path.is_file()
            || !["yml", "yaml", "json", "toml"].contains(&ext)
            || path.to_string_lossy().ends_with("TODO.yml")
        {
            continue;
        }

        let content = std::fs::read_to_string(path)?;
        let keys = match parse_keys(&content, ext) {
            Ok(keys) => keys,
            Err(err) => {
                // This is only a hint, loading the file reports the errors that matter.
                eprintln!(
                    "Skip `{}` for unused translations, reason: {err}",
                    path.display()
                );
                continue;
            }
        };
        // Print `locales/en.yml`, not `././locales/en.yml`.
        let file: PathBuf = path
            .components()
            .filter(|component| *component != Component::CurDir)
            .collect();
        stale.extend(
            keys.into_iter()
                .filter(|(key, _)| !messages.contains_key(key) && !literal_keys.contains(key))
                .map(|(key, line)| StaleKey {
                    file: file.clone(),
                    line,
                    key,
                }),
        );
    }

    stale.sort();
    Ok(stale)
}

/// Return the translation keys of a locale file with their line numbers.
fn parse_keys(content: &str, ext: &str) -> Result<Vec<(String, usize)>, Error> {
    let mut root = match ext {
        "json" => {
            let line = Cell::new(1);
            let reader = LineReader {
                bytes: content.as_bytes(),
                line: &line,
            };
            let mut de = serde_json::Deserializer::from_reader(reader);
            NodeSeed(KeyFormat::Json(&line)).deserialize(&mut de)?
        }
        "toml" => toml::from_str::<TomlNode>(content)?.0,
        _ => serde_saphyr::from_str::<YamlNode>(content)?.0,
    };

    let mut version = 1;
    if let Node::Map(entries) = &mut root {
        entries.retain(|entry| {
            let is_version = entry.key == "_version";
            if let (true, Node::Number(number)) = (is_version, &entry.node) {
                version = *number;
            }
            !is_version
        });
    }

    let mut keys = vec![];
    if version == 2 {
        collect_v2(&mut keys, "", &root);
    } else {
        collect_v1(&mut keys, "", &root);
    }
    if ext == "toml" {
        let line_ends: Vec<usize> = content.match_indices('\n').map(|(at, _)| at).collect();
        for (_, position) in &mut keys {
            *position = 1 + line_ends.partition_point(|end| end < position);
        }
    }
    Ok(keys)
}

/// `key: text`, the file name is the locale.
fn collect_v1(keys: &mut Vec<(String, usize)>, prefix: &str, node: &Node) {
    let Node::Map(entries) = node else { return };
    for entry in entries {
        let key = join_key(prefix, &entry.key);
        match entry.node {
            Node::Map(_) => collect_v1(keys, &key, &entry.node),
            _ => keys.push((key, entry.position)),
        }
    }
}

/// `key: { locale: text }`, a key can have both texts and nested keys.
fn collect_v2(keys: &mut Vec<(String, usize)>, prefix: &str, node: &Node) {
    let Node::Map(entries) = node else { return };
    for entry in entries {
        let Node::Map(children) = &entry.node else {
            continue;
        };
        let key = join_key(prefix, &entry.key);
        if children.iter().any(|it| matches!(it.node, Node::Text)) {
            keys.push((key.clone(), entry.position));
        }
        collect_v2(keys, &key, &entry.node);
    }
}

fn join_key(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

enum Node {
    Map(Vec<Entry>),
    Text,
    Number(u64),
    Other,
}

struct Entry {
    key: String,
    /// The line of the key, or its byte offset in TOML.
    position: usize,
    node: Node,
}

/// How to get the position of a map key, serde itself has no positions.
#[derive(Clone, Copy)]
enum KeyFormat<'a> {
    Yaml,
    Toml,
    /// The line `serde_json` has read up to, see [`LineReader`].
    Json(&'a Cell<usize>),
}

struct NodeSeed<'a>(KeyFormat<'a>);

impl<'de> DeserializeSeed<'de> for NodeSeed<'_> {
    type Value = Node;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Node, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for NodeSeed<'_> {
    type Value = Node;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a translation file")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let mut entries = vec![];
        loop {
            let key = match self.0 {
                KeyFormat::Yaml => map
                    .next_key::<serde_saphyr::Spanned<String>>()?
                    .map(|key| (key.referenced.line() as usize, key.value)),
                KeyFormat::Toml => map
                    .next_key::<toml::Spanned<String>>()?
                    .map(|key| (key.span().start, key.into_inner())),
                KeyFormat::Json(line) => map.next_key::<String>()?.map(|key| (line.get(), key)),
            };
            let Some((position, key)) = key else { break };
            let node = map.next_value_seed(NodeSeed(self.0))?;
            entries.push(Entry {
                key,
                position,
                node,
            });
        }
        Ok(Node::Map(entries))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Node::Other)
    }

    fn visit_str<E>(self, _: &str) -> Result<Node, E> {
        Ok(Node::Text)
    }

    fn visit_u64<E>(self, number: u64) -> Result<Node, E> {
        Ok(Node::Number(number))
    }

    fn visit_i64<E>(self, number: i64) -> Result<Node, E> {
        Ok(u64::try_from(number).map_or(Node::Other, Node::Number))
    }

    fn visit_f64<E>(self, _: f64) -> Result<Node, E> {
        Ok(Node::Other)
    }

    fn visit_bool<E>(self, _: bool) -> Result<Node, E> {
        Ok(Node::Other)
    }

    fn visit_unit<E>(self) -> Result<Node, E> {
        Ok(Node::Other)
    }

    fn visit_none<E>(self) -> Result<Node, E> {
        Ok(Node::Other)
    }
}

struct YamlNode(Node);

impl<'de> Deserialize<'de> for YamlNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        NodeSeed(KeyFormat::Yaml)
            .deserialize(deserializer)
            .map(Self)
    }
}

struct TomlNode(Node);

impl<'de> Deserialize<'de> for TomlNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        NodeSeed(KeyFormat::Toml)
            .deserialize(deserializer)
            .map(Self)
    }
}

/// Hands out one byte at a time and counts the lines. `serde_json` reads no further than the
/// closing quote of a key, so `line` is the line of the key when it returns one.
struct LineReader<'a> {
    bytes: &'a [u8],
    line: &'a Cell<usize>,
}

impl Read for LineReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let (Some((&byte, rest)), Some(out)) = (self.bytes.split_first(), buf.first_mut()) else {
            return Ok(0);
        };
        *out = byte;
        self.bytes = rest;
        if byte == b'\n' {
            self.line.set(self.line.get() + 1);
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extractor::extract;
    use indoc::indoc;
    use std::collections::HashMap;

    fn keys(content: &str, ext: &str) -> Vec<(String, usize)> {
        let mut keys = parse_keys(content, ext).unwrap();
        keys.sort_by_key(|(_, line)| *line);
        keys
    }

    fn expected(keys: &[(&str, usize)]) -> Vec<(String, usize)> {
        keys.iter().map(|(k, l)| (k.to_string(), *l)).collect()
    }

    #[test]
    fn test_parse_keys_v1() {
        let want = expected(&[
            ("hello", 3),
            ("messages.zero", 6),
            ("messages.other", 7),
            ("last", 9),
        ]);

        let yaml = indoc! {r#"
            # Comment
            _version: 1
            hello: |
              Hello
            messages:
              zero: ""
              "other": 1

            last: ~
        "#};
        assert_eq!(keys(yaml, "yml"), want);

        let json = indoc! {r#"
            {
              "_version": 1,
              "hello": "Hello\n\ud83d\ude00",

              "messages": {
                "zero": "",
                "other": 1
              },
              "last"
                : null
            }
        "#};
        assert_eq!(keys(json, "json"), want);

        let toml = indoc! {r#"
            # 注释
            _version = 1
            hello = "Hello"

            [messages]
            zero = ""
            "other" = 1
            [last]
        "#};
        assert_eq!(keys(toml, "toml"), want[..3]);
    }

    #[test]
    fn test_parse_keys_v2() {
        let yaml = indoc! {r#"
            _version: 2
            hello:
              en: Hello
              zh-CN: 你好
            menu:
              file:
                en: File
              edit: { en: Edit }
            both:
              en: Both
              nested:
                en: Nested
            menu.view:
              en: View
        "#};
        assert_eq!(
            keys(yaml, "yaml"),
            expected(&[
                ("hello", 2),
                ("menu.file", 6),
                ("menu.edit", 8),
                ("both", 9),
                ("both.nested", 11),
                ("menu.view", 13),
            ])
        );
    }

    #[test]
    fn test_find_stale_keys() {
        let dir = std::env::temp_dir().join(format!("rust-i18n-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("en.yml"),
            "hello: Hello\nold: Old\ntable: Table\nkey_value: Text\nviews:\n  title: Title\n",
        )
        .unwrap();
        std::fs::write(dir.join("zh.json"), "{\n\"hello\": \"\",\n\"old\": \"\"}").unwrap();
        // TOML dates have no key positions.
        std::fs::write(dir.join("skip.toml"), "old = 2024-01-01").unwrap();
        std::fs::write(dir.join("TODO.yml"), "todo: Todo\n").unwrap();
        std::fs::write(dir.join("README.md"), "old").unwrap();

        let source = r#"
            const KEY: &str = "views.title";
            /// old
            fn main() {
                t!("hello");
                tkv!("key_value");
                for key in ["table"] { t!(key); }
            }
        "#;
        let cfg = I18nConfig::default();
        let mut messages = HashMap::new();
        extract(&mut messages, &"main.rs".into(), source, cfg.clone()).unwrap();
        let mut literal_keys = HashSet::new();
        collect_literal_keys(&mut literal_keys, source, &cfg).unwrap();

        let stale = find_stale_keys(&dir, &messages, &literal_keys).unwrap();
        let missing = find_stale_keys(dir.join("missing"), &messages, &literal_keys).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(
            stale.iter().map(|it| it.to_string()).collect::<Vec<_>>(),
            [
                format!("{}:2     old", dir.join("en.yml").display()),
                format!("{}:3     old", dir.join("zh.json").display()),
            ]
        );
        assert_eq!(missing, []);
    }

    #[test]
    fn test_collect_literal_keys_minified() {
        let cfg = I18nConfig {
            minify_key: true,
            minify_key_len: 24,
            minify_key_prefix: "t_".into(),
            minify_key_thresh: 4,
            ..Default::default()
        };
        let mut keys = HashSet::new();
        collect_literal_keys(&mut keys, r#"const A: &str = "Hello, world!";"#, &cfg).unwrap();
        assert!(keys.contains("t_1LokVzuiIrh1xByyZG4wjZ"));
    }
}
