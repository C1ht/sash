// SPDX-License-Identifier: Apache-2.0

//! A tray item's menu (com.canonical.dbusmenu; docs/tray-investigation.md, section 5):
//! the layout the app sends, checked and capped. Labels are client text without the
//! access-key marks (no mnemonics in v1); shortcuts and icons are not kept (the menu
//! style has neither); invisible items are left out.

use sash_text::ClientText;
use zbus::zvariant::{Structure, Value};

/// Items in a menu, all levels together.
pub const ITEMS: usize = 144;
/// Levels: the menu, a submenu, a submenu in that.
pub const DEPTH: usize = 3;
/// The properties asked for (the rest are not used).
pub const PROPERTIES: [&str; 7] = [
    "type",
    "label",
    "enabled",
    "visible",
    "toggle-type",
    "toggle-state",
    "children-display",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    None,
    Check(bool),
    Radio(bool),
}

/// One menu entry.
#[derive(Clone, PartialEq)]
pub struct Entry {
    /// The app's id for it ("clicked" names it).
    pub id: i32,
    pub label: ClientText,
    pub enabled: bool,
    pub separator: bool,
    pub toggle: Toggle,
    /// It opens a submenu (its children; empty if they were beyond the caps).
    pub submenu: bool,
    pub children: Vec<Entry>,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Entry({}, {} children)", self.id, self.children.len())
    }
}

/// A label without its access-key marks: "_" before a letter goes, "__" is "_".
pub fn label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '_' {
            if chars.peek() == Some(&'_') {
                chars.next();
                out.push('_');
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn inner<'a>(v: &'a Value<'a>) -> &'a Value<'a> {
    match v {
        Value::Value(b) => b,
        other => other,
    }
}

/// The entries of a GetLayout reply's root (its children), at most [`ITEMS`] in all
/// and [`DEPTH`] levels deep.
pub fn parse(root: &Structure<'_>) -> Vec<Entry> {
    let mut count = 0;
    match root.fields() {
        [_, _, Value::Array(children)] => entries(children.inner(), 1, &mut count),
        _ => Vec::new(),
    }
}

fn entries(children: &[Value<'_>], depth: usize, count: &mut usize) -> Vec<Entry> {
    let mut out = Vec::new();
    for child in children {
        if *count >= ITEMS {
            break;
        }
        let Value::Structure(s) = inner(child) else {
            continue;
        };
        let [Value::I32(id), Value::Dict(props), Value::Array(kids)] = s.fields() else {
            continue;
        };
        let mut e = Entry {
            id: *id,
            label: ClientText::default(),
            enabled: true,
            separator: false,
            toggle: Toggle::None,
            submenu: false,
            children: Vec::new(),
        };
        let (mut visible, mut toggle_type, mut state) = (true, String::new(), 0);
        for (key, value) in props.iter() {
            let Value::Str(key) = key else { continue };
            match (key.as_str(), inner(value)) {
                ("type", Value::Str(t)) => e.separator = t.as_str() == "separator",
                ("label", Value::Str(l)) => e.label = ClientText::from(label(l).as_str()),
                ("enabled", Value::Bool(b)) => e.enabled = *b,
                ("visible", Value::Bool(b)) => visible = *b,
                ("toggle-type", Value::Str(t)) => toggle_type = t.as_str().to_owned(),
                ("toggle-state", Value::I32(i)) => state = *i,
                ("children-display", Value::Str(d)) => e.submenu = d.as_str() == "submenu",
                _ => {}
            }
        }
        if !visible {
            continue;
        }
        e.toggle = match toggle_type.as_str() {
            "checkmark" => Toggle::Check(state == 1),
            "radio" => Toggle::Radio(state == 1),
            _ => Toggle::None,
        };
        *count += 1;
        e.submenu |= !kids.inner().is_empty();
        if e.submenu && depth < DEPTH {
            e.children = entries(kids.inner(), depth + 1, count);
        }
        out.push(e);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;

    use zbus::zvariant::{OwnedValue, StructureBuilder};

    use super::*;

    /// A layout node as an app sends it: (id, props, children as variants).
    pub(crate) fn node(
        id: i32,
        props: &[(&str, Value<'static>)],
        kids: Vec<Structure<'static>>,
    ) -> Structure<'static> {
        let map: HashMap<String, OwnedValue> = props
            .iter()
            .map(|(k, v)| ((*k).to_owned(), OwnedValue::try_from(v.clone()).unwrap()))
            .collect();
        let kids: Vec<OwnedValue> = kids
            .into_iter()
            .map(|s| OwnedValue::try_from(Value::Structure(s)).unwrap())
            .collect();
        StructureBuilder::new()
            .add_field(id)
            .add_field(map)
            .add_field(kids)
            .build()
            .unwrap()
    }

    #[test]
    fn labels_lose_their_access_keys() {
        assert_eq!(label("_Open"), "Open");
        assert_eq!(label("Save _As…"), "Save As…");
        assert_eq!(label("snake__case"), "snake_case");
        assert_eq!(label("trailing_"), "trailing");
        assert_eq!(label(""), "");
    }

    #[test]
    fn a_layout_is_read_checked_and_capped() {
        let s = |t: &str| Value::from(t.to_owned());
        let root = node(
            0,
            &[],
            vec![
                node(1, &[("label", s("_Show"))], vec![]),
                node(2, &[("type", s("separator"))], vec![]),
                node(
                    3,
                    &[
                        ("label", s("Mute")),
                        ("toggle-type", s("checkmark")),
                        ("toggle-state", Value::I32(1)),
                    ],
                    vec![],
                ),
                node(
                    4,
                    &[("label", s("Hidden")), ("visible", Value::Bool(false))],
                    vec![],
                ),
                node(
                    5,
                    &[("label", s("Off")), ("enabled", Value::Bool(false))],
                    vec![],
                ),
                node(
                    6,
                    &[("label", s("More")), ("children-display", s("submenu"))],
                    vec![node(
                        7,
                        &[("label", s("Inner"))],
                        vec![node(8, &[("label", s("Deep"))], vec![node(9, &[], vec![])])],
                    )],
                ),
            ],
        );
        let menu = parse(&root);
        assert_eq!(
            menu.iter().map(|e| e.id).collect::<Vec<_>>(),
            [1, 2, 3, 5, 6],
            "invisible left out"
        );
        assert!(menu[1].separator);
        assert_eq!(menu[2].toggle, Toggle::Check(true));
        assert!(!menu[3].enabled);
        assert!(menu[4].submenu);
        let inner = &menu[4].children[0];
        assert_eq!(inner.id, 7);
        let deep = &inner.children[0];
        assert_eq!(deep.id, 8, "the third level is kept");
        assert!(deep.submenu && deep.children.is_empty(), "a fourth is not");

        // At most 144 items in all.
        let many = node(0, &[], (0..500).map(|i| node(i, &[], vec![])).collect());
        assert_eq!(parse(&many).len(), ITEMS);
    }
}
