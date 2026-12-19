use crate::{config::DEFAULT_MAX_DEPTH, from_str, Error, SerdeXml};
use rstest::rstest;
use serde::Deserialize;

fn nested(name: &str, depth: usize) -> String {
    format!(
        "{}{}",
        format!("<{name}>").repeat(depth),
        format!("</{name}>").repeat(depth)
    )
}

mod given_recursive_optional_field {
    use super::*;

    #[derive(Debug, Deserialize)]
    struct Node {
        node: Option<Box<Node>>,
    }

    fn depth_of(node: &Node) -> usize {
        let mut depth = 1;
        let mut current = node;
        while let Some(child) = &current.node {
            depth += 1;
            current = child;
        }
        depth
    }

    #[rstest]
    #[case::shallow(1)]
    #[case::medium(10)]
    #[case::at_default_limit(DEFAULT_MAX_DEPTH)]
    #[test_log::test]
    fn when_within_default_max_depth(#[case] depth: usize) {
        let node = from_str::<Node>(&nested("node", depth)).unwrap();
        assert_eq!(depth_of(&node), depth);
    }

    #[rstest]
    #[case::just_over_default_limit(DEFAULT_MAX_DEPTH + 1)]
    #[case::far_over_default_limit(DEFAULT_MAX_DEPTH * 2)]
    #[test_log::test]
    fn when_deeper_than_default_max_depth(#[case] depth: usize) {
        let error = from_str::<Node>(&nested("node", depth)).unwrap_err();
        assert!(matches!(
            error,
            Error::MaxDepthExceeded {
                max_depth: DEFAULT_MAX_DEPTH
            }
        ));
    }

    #[test_log::test]
    fn when_nesting_would_overflow_the_stack() {
        // Deep enough to overflow a 2 MiB stack without a depth limit.
        let text = nested("node", 10_000);
        let result = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || from_str::<Node>(&text).map(|_| ()))
            .unwrap()
            .join()
            .unwrap();
        assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
    }

    #[rstest]
    #[case::lower_limit_reached(5, 5, true)]
    #[case::lower_limit_exceeded(5, 6, false)]
    #[case::higher_limit_reached(300, 300, true)]
    #[case::higher_limit_exceeded(300, 301, false)]
    #[test_log::test]
    fn when_max_depth_is_configured(
        #[case] max_depth: usize,
        #[case] depth: usize,
        #[case] ok: bool,
    ) {
        let result = SerdeXml::new()
            .max_depth(max_depth)
            .from_str::<Node>(&nested("node", depth));
        if ok {
            assert_eq!(depth_of(&result.unwrap()), depth);
        } else {
            assert!(matches!(
                result,
                Err(Error::MaxDepthExceeded { max_depth: m }) if m == max_depth
            ));
        }
    }
}

mod given_recursive_sequence_field {
    use super::*;

    #[derive(Debug, Deserialize)]
    struct Node {
        #[serde(default)]
        node: Vec<Node>,
    }

    fn depth_of(node: &Node) -> usize {
        1 + node.node.iter().map(depth_of).max().unwrap_or(0)
    }

    // Each level is a struct inside a sequence, so it counts twice.
    #[rstest]
    #[case::within_limit(DEFAULT_MAX_DEPTH / 2, true)]
    #[case::over_limit(DEFAULT_MAX_DEPTH / 2 + 1, false)]
    #[test_log::test]
    fn when_deserialize(#[case] depth: usize, #[case] ok: bool) {
        let result = from_str::<Node>(&nested("node", depth));
        if ok {
            assert_eq!(depth_of(&result.unwrap()), depth);
        } else {
            assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
        }
    }

    #[test_log::test]
    fn when_wide_but_shallow() {
        let text = format!("<node>{}</node>", "<node><node /></node>".repeat(1_000));
        let node = from_str::<Node>(&text).unwrap();
        assert_eq!(node.node.len(), 1_000);
    }
}

mod given_recursive_enum {
    use super::*;

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Expr {
        Not(Box<Expr>),
        Value(String),
    }

    #[derive(Debug, Deserialize)]
    struct Document {
        expr: Expr,
    }

    fn document(nots: usize) -> String {
        format!(
            "<document><expr>{}<value>x</value>{}</expr></document>",
            "<not>".repeat(nots),
            "</not>".repeat(nots)
        )
    }

    #[test_log::test]
    fn when_within_max_depth() {
        let mut expr = from_str::<Document>(&document(10)).unwrap().expr;
        let mut nots = 0;
        while let Expr::Not(inner) = expr {
            nots += 1;
            expr = *inner;
        }
        assert_eq!(nots, 10);
        assert!(matches!(expr, Expr::Value(value) if value == "x"));
    }

    #[test_log::test]
    fn when_deeper_than_max_depth() {
        let result = from_str::<Document>(&document(1_000));
        assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
    }
}

mod given_recursive_choice_sequence {
    use super::*;

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Item {
        Group {
            #[serde(rename = "#content")]
            items: Vec<Item>,
        },
        Leaf,
    }

    #[derive(Debug, Deserialize)]
    struct Document {
        #[serde(rename = "#content")]
        items: Vec<Item>,
    }

    fn document(groups: usize) -> String {
        format!(
            "<document>{}<leaf />{}</document>",
            "<group>".repeat(groups),
            "</group>".repeat(groups)
        )
    }

    fn depth_of(items: &[Item]) -> usize {
        items
            .iter()
            .map(|item| match item {
                Item::Group { items } => 1 + depth_of(items),
                Item::Leaf => 0,
            })
            .max()
            .unwrap_or(0)
    }

    #[test_log::test]
    fn when_within_max_depth() {
        let document = from_str::<Document>(&document(10)).unwrap();
        assert_eq!(depth_of(&document.items), 10);
    }

    // The error must not be mistaken for the end of the sequence.
    #[test_log::test]
    fn when_deeper_than_max_depth() {
        let result = from_str::<Document>(&document(1_000));
        assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
    }
}

mod given_recursive_map {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Debug, Deserialize)]
    struct Tree(BTreeMap<String, Tree>);

    fn depth_of(tree: &Tree) -> usize {
        1 + tree.0.values().map(depth_of).max().unwrap_or(0)
    }

    // Each level is a newtype struct around a map, so it counts twice.
    #[rstest]
    #[case::within_limit(DEFAULT_MAX_DEPTH / 2, true)]
    #[case::over_limit(DEFAULT_MAX_DEPTH / 2 + 1, false)]
    #[test_log::test]
    fn when_deserialize_newtype_root(#[case] depth: usize, #[case] ok: bool) {
        let result = from_str::<Tree>(&nested("a", depth));
        if ok {
            assert_eq!(depth_of(&result.unwrap()), depth);
        } else {
            assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
        }
    }

    #[test_log::test]
    fn when_deserialize_map_root() {
        let result = from_str::<BTreeMap<String, Tree>>(&nested("a", 1_000));
        assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
        let map = from_str::<BTreeMap<String, Tree>>(&nested("a", 10)).unwrap();
        assert_eq!(map.values().map(depth_of).max(), Some(9));
    }

    // The root map is one level and each Tree below it is two.
    #[rstest]
    #[case::at_limit(DEFAULT_MAX_DEPTH / 2, true)]
    #[case::just_over_limit(DEFAULT_MAX_DEPTH / 2 + 1, false)]
    #[test_log::test]
    fn when_deserialize_map_root_at_boundary(#[case] depth: usize, #[case] ok: bool) {
        let result = from_str::<BTreeMap<String, Tree>>(&nested("a", depth));
        if ok {
            assert_eq!(
                result.unwrap().values().map(depth_of).max(),
                Some(depth - 1)
            );
        } else {
            assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
        }
    }
}

mod given_recursive_enum_at_root {
    use super::*;

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Expr {
        Not(Box<Expr>),
        Value(String),
    }

    fn document(nots: usize) -> String {
        format!(
            "<expr>{}<value>x</value>{}</expr>",
            "<not>".repeat(nots),
            "</not>".repeat(nots)
        )
    }

    #[test_log::test]
    fn when_within_max_depth() {
        let mut expr = from_str::<Expr>(&document(10)).unwrap();
        let mut nots = 0;
        while let Expr::Not(inner) = expr {
            nots += 1;
            expr = *inner;
        }
        assert_eq!(nots, 10);
        assert!(matches!(expr, Expr::Value(value) if value == "x"));
    }

    #[test_log::test]
    fn when_deeper_than_max_depth() {
        let result = from_str::<Expr>(&document(1_000));
        assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
    }

    // The root enum and each `not` below it count one level each.
    #[test_log::test]
    fn when_at_boundary() {
        assert!(from_str::<Expr>(&document(DEFAULT_MAX_DEPTH - 1)).is_ok());
        assert!(matches!(
            from_str::<Expr>(&document(DEFAULT_MAX_DEPTH)),
            Err(Error::MaxDepthExceeded { .. })
        ));
    }
}

mod given_newtype_root {
    use super::*;

    #[derive(Debug, Deserialize)]
    struct Node {
        node: Option<Box<Node>>,
    }

    #[derive(Debug, Deserialize)]
    struct Document(Node);

    fn depth_of(node: &Node) -> usize {
        1 + node.node.as_deref().map(depth_of).unwrap_or(0)
    }

    #[test_log::test]
    fn when_deserialize() {
        // The root newtype counts as a level, so the wrapped Node can nest one level less.
        let ok = format!(
            "<document>{}</document>",
            nested("node", DEFAULT_MAX_DEPTH - 1)
        );
        assert_eq!(
            depth_of(&from_str::<Document>(&ok).unwrap().0),
            DEFAULT_MAX_DEPTH - 1
        );
        let too_deep = format!("<document>{}</document>", nested("node", DEFAULT_MAX_DEPTH));
        assert!(matches!(
            from_str::<Document>(&too_deep),
            Err(Error::MaxDepthExceeded { .. })
        ));
    }
}

mod given_recursive_type_in_text {
    use super::*;
    use std::collections::BTreeMap;

    // In text, a variant name is followed by the same text again, so `not` never ends.
    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Expr {
        Not(Box<Expr>),
        Value(String),
    }

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    struct Loop(Box<Option<Loop>>);

    #[derive(Debug, Deserialize)]
    struct Document {
        #[serde(rename = "@e")]
        e: Expr,
    }

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    struct LoopDocument {
        #[serde(rename = "@l")]
        l: Loop,
    }

    #[test_log::test]
    fn when_deserialize_map_value_from_text() {
        let result = from_str::<BTreeMap<String, Expr>>("<m>not</m>");
        assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
    }

    #[test_log::test]
    fn when_deserialize_enum_from_attribute() {
        let result = from_str::<Document>(r#"<doc e="not"/>"#);
        assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
        let document = from_str::<Document>(r#"<doc e="value"/>"#).unwrap();
        assert!(matches!(document.e, Expr::Value(value) if value == "value"));
    }

    #[test_log::test]
    fn when_deserialize_newtype_from_attribute() {
        let result = from_str::<LoopDocument>(r#"<doc l="x"/>"#);
        assert!(matches!(result, Err(Error::MaxDepthExceeded { .. })));
    }

    #[test_log::test]
    fn when_deserialize_map_value_with_configured_limit() {
        let result = SerdeXml::new()
            .max_depth(5)
            .from_str::<BTreeMap<String, Expr>>("<m>not</m>");
        assert!(matches!(
            result,
            Err(Error::MaxDepthExceeded { max_depth: 5 })
        ));
    }
}

// Text is read at the depth of the element around it, so a newtype in text needs one
// level more than the elements above it.
mod given_newtype_in_text {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Debug, Deserialize)]
    struct Word(String);

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    enum Item {
        #[serde(rename = "#text")]
        Text(Word),
        #[serde(rename = "b")]
        Bold(String),
    }

    #[derive(Debug, Deserialize)]
    struct Document {
        item: Item,
    }

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    struct Node {
        node: Option<Box<Node>>,
        #[serde(rename = "@v")]
        v: Option<Word>,
    }

    fn at_depth<T: for<'de> Deserialize<'de>>(
        max_depth: usize,
        xml: &str,
    ) -> crate::error::Result<T> {
        SerdeXml::new().max_depth(max_depth).from_str::<T>(xml)
    }

    #[test_log::test]
    fn when_deserialize_text_variant() {
        // Document, Item, then Word in the text.
        let xml = "<document><item>hello</item></document>";
        let document = at_depth::<Document>(3, xml).unwrap();
        assert!(matches!(document.item, Item::Text(Word(text)) if text == "hello"));
        assert!(matches!(
            at_depth::<Document>(2, xml),
            Err(Error::MaxDepthExceeded { max_depth: 2 })
        ));
    }

    #[test_log::test]
    fn when_deserialize_attribute() {
        // Three Nodes, then Word in the attribute.
        let xml = r#"<node><node><node v="x"/></node></node>"#;
        assert!(at_depth::<Node>(4, xml).is_ok());
        assert!(matches!(
            at_depth::<Node>(3, xml),
            Err(Error::MaxDepthExceeded { max_depth: 3 })
        ));
        assert!(at_depth::<Node>(3, "<node><node><node/></node></node>").is_ok());
    }

    #[test_log::test]
    fn when_deserialize_map_text() {
        // The map, then Word in its text.
        let map = at_depth::<BTreeMap<String, Word>>(2, "<m>hello</m>").unwrap();
        assert_eq!(
            map.values().map(|w| w.0.as_str()).collect::<Vec<_>>(),
            ["hello"]
        );
        assert!(matches!(
            at_depth::<BTreeMap<String, Word>>(1, "<m>hello</m>"),
            Err(Error::MaxDepthExceeded { max_depth: 1 })
        ));
    }
}
