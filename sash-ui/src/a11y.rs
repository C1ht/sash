// SPDX-License-Identifier: Apache-2.0

//! Screen readers (owner, 2026-12-20, "Accessibility"; docs/accessibility-investigation.md,
//! step A1): sash-ui's widget tree handed to AccessKit, which serves it on the AT-SPI bus
//! to Orca.
//!
//! - One [`Bridge`] (one AccessKit adapter) per window and layer surface the app exposes
//!   ([`crate::app::App::accessible`]); its popups are subtrees of it.
//! - Nothing is built or sent until a screen reader turns `org.a11y.Status.IsEnabled` on:
//!   AccessKit's own thread watches that and calls nothing of ours before. Then the
//!   activation handler only posts a [`Message`] (sash-ui's `Ui` is not `Send`) and
//!   returns no tree; the main loop builds the whole tree and hands it over with
//!   `update_if_active`, and after that only the nodes that changed.
//! - Node ids are stable across a page built again: each is a hash of its parent's id, its
//!   role, its name and its place among siblings of the same role and name, never the
//!   widget's slot. A screen reader keeps its place when Settings builds a page again.
//! - Actions (a click, focus, scroll into view, a slider's steps) come back as messages
//!   and become what the keyboard does: the widget is focused and Enter, or an arrow, is
//!   given to the app like a key.
//! - Password fields expose one bullet per character, never the text.
//! - Client text (app names, file names) is what a screen reader reads, so it goes into
//!   the tree; this module logs nothing and has no Debug output of any text.
//!
//! The adapter connects to the session bus only in processes whose `main` called
//! [`enable`] (tests never reach the owner's buses).

use std::{
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use accesskit::{
    Action as AxAction, ActionData, ActionHandler, ActionRequest, ActivationHandler,
    DeactivationHandler, HasPopup, Node as AxNode, NodeId as AxId, Rect as AxRect, Role as AxRole,
    TextPosition, TextSelection, Toggled, TreeId, TreeInfo, TreeUpdate,
};

use crate::{
    geometry::Rect,
    input::Key,
    tree::{AccessRole, ButtonStyle, Kind, Node, NodeId, Role, Text},
    ui::Ui,
};

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Lets this process expose its surfaces to screen readers: called only from an app's
/// `main` (the adapter then connects to the session bus; tests call it after pointing
/// the process at a private bus).
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

/// Whether [`enable`] was called.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// What a window or a layer surface shows a screen reader.
pub struct Accessible<'a> {
    pub ui: &'a Ui,
    /// The window's name (its title), or the panel's ("Launcher").
    pub name: Text,
    /// Announced as a dialog rather than a window.
    pub dialog: bool,
}

/// One part of a tree: the surface's own widgets (the first part) or a popup's.
pub struct Part<'a> {
    pub ui: &'a Ui,
    /// The popup's name (unused for the first part).
    pub name: Option<&'a Text>,
}

/// From AccessKit's thread to the main loop; the number is the root surface. No Debug:
/// an action may carry text a screen reader sent.
pub enum Message {
    /// A screen reader wants this root's tree: build it and send it whole.
    Activated(u32),
    /// No screen reader any more: forget what was sent.
    Deactivated(u32),
    Action(u32, ActionRequest),
}

/// What an action does, in keyboard terms: focus the widget (of part `part`), bring it
/// into view, then give the app these keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub part: usize,
    pub node: NodeId,
    pub focus: bool,
    pub scroll: bool,
    pub keys: Vec<Key>,
}

/// The most keys one action gives (a slider set to a value far away).
const MAX_KEYS: usize = 256;

/// The window's own node.
const ROOT: AxId = AxId(1);

/// One AccessKit adapter and what it was last sent.
pub struct Bridge {
    adapter: accesskit_unix::Adapter,
    /// Bumped by the activation handler (on AccessKit's thread) each time a screen reader
    /// asks for the tree: a tree built for an older activation is sent whole again.
    activations: Arc<AtomicU64>,
    built_for: u64,
    sent: HashMap<AxId, AxNode>,
    /// Trees built so far (tests: none while no screen reader listens).
    trees_built: u64,
}

/// Posts a message from AccessKit's thread.
type Post = Box<dyn Fn(Message) + Send>;

struct Activation {
    root: u32,
    activations: Arc<AtomicU64>,
    post: Post,
}

impl ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.activations.fetch_add(1, Ordering::SeqCst);
        (self.post)(Message::Activated(self.root));
        // The main loop sends the whole tree (`Bridge::update`).
        None
    }
}

struct Actions {
    root: u32,
    post: Post,
}

impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        (self.post)(Message::Action(self.root, request));
    }
}

struct Deactivation {
    root: u32,
    post: Post,
}

impl DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {
        (self.post)(Message::Deactivated(self.root));
    }
}

impl Bridge {
    /// An adapter for root surface `root`; `post` hands AccessKit's messages to the main
    /// loop (a calloop channel in the runtime).
    pub fn new(root: u32, post: impl Fn(Message) + Send + Clone + 'static) -> Self {
        let activations = Arc::new(AtomicU64::new(0));
        let adapter = accesskit_unix::Adapter::new(
            Activation {
                root,
                activations: Arc::clone(&activations),
                post: Box::new(post.clone()),
            },
            Actions {
                root,
                post: Box::new(post.clone()),
            },
            Deactivation {
                root,
                post: Box::new(post),
            },
        );
        Self {
            adapter,
            activations,
            built_for: 0,
            sent: HashMap::new(),
            trees_built: 0,
        }
    }

    /// Sends the tree if a screen reader listens (else builds nothing): whole after an
    /// activation, else only the nodes that changed. `focus_part` is the part holding
    /// the keyboard (a popup with a grab, else the first).
    pub fn update(&mut self, name: &Text, dialog: bool, parts: &[Part<'_>], focus_part: usize) {
        let Self {
            adapter,
            activations,
            built_for,
            sent,
            trees_built,
        } = self;
        adapter.update_if_active(|| {
            // Read under the adapter's lock, after the activation handler ran.
            let generation = activations.load(Ordering::SeqCst);
            let built = build(name, dialog, parts, focus_part);
            *trees_built += 1;
            let whole = generation != *built_for || sent.is_empty();
            *built_for = generation;
            let nodes: Vec<(AxId, AxNode)> = if whole {
                built.nodes.clone()
            } else {
                built
                    .nodes
                    .iter()
                    .filter(|(id, node)| sent.get(id) != Some(node))
                    .cloned()
                    .collect()
            };
            *sent = built.nodes.into_iter().collect();
            TreeUpdate {
                nodes,
                tree: whole.then(|| TreeInfo {
                    root: ROOT,
                    toolkit_name: Some("sash-ui".to_owned()),
                    toolkit_version: None,
                }),
                tree_id: TreeId::ROOT,
                focus: built.focus,
            }
        });
    }

    /// The window gained or lost the keyboard.
    pub fn window_focus(&mut self, focused: bool) {
        self.adapter.update_window_focus_state(focused);
    }

    /// The screen reader went away: what was sent is forgotten.
    pub fn deactivated(&mut self) {
        self.sent.clear();
        self.built_for = 0;
    }

    /// Trees built so far (tests and measurements: zero while no screen reader listens).
    pub fn trees_built(&self) -> u64 {
        self.trees_built
    }

    /// Nodes sent and kept (tests).
    pub fn nodes_sent(&self) -> usize {
        self.sent.len()
    }
}

/// What `request` does to the tree as it is now (the ids are worked out again, so a page
/// built since the screen reader read it is still found); None: nothing.
pub fn plan(request: &ActionRequest, name: &Text, parts: &[Part<'_>]) -> Option<Plan> {
    let built = build(name, false, parts, 0);
    let &(part, node) = built.targets.get(&request.target_node)?;
    let ui = parts.get(part)?.ui;
    let widget = ui.tree().get(node)?;
    let focusable = ui.tree().is_focusable(node);
    let plan = |focus: bool, scroll: bool, keys: Vec<Key>| Plan {
        part,
        node,
        focus,
        scroll,
        keys,
    };
    match request.action {
        AxAction::ScrollIntoView => Some(plan(false, true, Vec::new())),
        AxAction::Focus if focusable => Some(plan(true, false, Vec::new())),
        AxAction::Click if focusable => {
            let keys = match widget.kind {
                // A click into a field only puts the caret there.
                Kind::TextField(_) => Vec::new(),
                _ => vec![Key::Enter],
            };
            Some(plan(true, false, keys))
        }
        AxAction::Increment | AxAction::Decrement if focusable => {
            let Kind::Slider(_) = widget.kind else {
                return None;
            };
            let key = if request.action == AxAction::Increment {
                Key::Right
            } else {
                Key::Left
            };
            Some(plan(true, false, vec![key]))
        }
        AxAction::SetValue if focusable => {
            let Kind::Slider(s) = &widget.kind else {
                return None;
            };
            let Some(ActionData::NumericValue(v)) = request.data else {
                return None;
            };
            if !v.is_finite() {
                return None;
            }
            let to = v.round().clamp(0.0, f64::from(s.stops - 1)) as i64;
            let by = to - i64::from(s.value);
            let key = if by > 0 { Key::Right } else { Key::Left };
            let steps = by.unsigned_abs() as usize / usize::from(s.step.max(1));
            let keys = vec![key; steps.min(MAX_KEYS)];
            Some(plan(true, false, keys))
        }
        _ => None,
    }
}

/// Focuses and reveals what a plan says (the keys are the caller's to give the app).
pub fn apply(ui: &mut Ui, plan: &Plan) {
    if plan.focus {
        ui.set_focus(Some(plan.node));
    }
    if plan.scroll {
        ui.scroll_into_view(plan.node);
    }
}

/// A tree as AccessKit takes it, and which widget each node is.
struct Built {
    nodes: Vec<(AxId, AxNode)>,
    focus: AxId,
    targets: HashMap<AxId, (usize, NodeId)>,
}

/// The text a screen reader reads (client text included: see the module's notes).
fn plain(text: &Text) -> String {
    match text {
        Text::Own(s) => s.to_string(),
        Text::Client(c) => c.for_assistive_technology(),
    }
}

fn bounds(rect: Rect) -> AxRect {
    AxRect {
        x0: f64::from(rect.x),
        y0: f64::from(rect.y),
        x1: f64::from(rect.x + rect.w),
        y1: f64::from(rect.y + rect.h),
    }
}

struct Builder<'a> {
    parts: &'a [Part<'a>],
    focus_part: usize,
    nodes: Vec<(AxId, AxNode)>,
    used: HashSet<u64>,
    targets: HashMap<AxId, (usize, NodeId)>,
    focus: Option<AxId>,
}

fn build(name: &Text, dialog: bool, parts: &[Part<'_>], focus_part: usize) -> Built {
    let mut b = Builder {
        parts,
        focus_part,
        nodes: Vec::new(),
        used: HashSet::from([ROOT.0]),
        targets: HashMap::new(),
        focus: None,
    };
    let mut children = Vec::new();
    let mut counts = HashMap::new();
    for (i, part) in parts.iter().enumerate() {
        let ui = part.ui;
        let top = ui.root();
        if i == 0 {
            b.walk_children(i, top, ROOT.0, &mut children, &mut counts, false);
            continue;
        }
        // A popup: a subtree under the window, named by the app, keyed by its place.
        let id = b.unique(hashed(ROOT.0, 0x706f_7075, "", i as u32));
        let role = ui
            .tree()
            .get(top)
            .and_then(Node::access_details)
            .and_then(|a| a.role)
            .map_or(AxRole::Group, ax_role);
        let mut node = AxNode::new(role);
        if let Some(n) = part.name.filter(|n| !n.is_empty()) {
            node.set_label(plain(n));
        }
        if let Some(r) = ui.tree().get(top).map(Node::rect) {
            node.set_bounds(bounds(r));
        }
        let mut own = Vec::new();
        let mut own_counts = HashMap::new();
        b.walk_children(i, top, id, &mut own, &mut own_counts, false);
        node.set_children(own);
        b.targets.insert(AxId(id), (i, top));
        b.nodes.push((AxId(id), node));
        children.push(AxId(id));
    }
    let mut root = AxNode::new(if dialog {
        AxRole::Dialog
    } else {
        AxRole::Window
    });
    if !name.is_empty() {
        root.set_label(plain(name));
    }
    if let Some(r) = parts
        .first()
        .and_then(|p| p.ui.tree().get(p.ui.root()))
        .map(Node::rect)
    {
        root.set_bounds(bounds(r));
    }
    root.set_children(children);
    b.nodes.push((ROOT, root));
    Built {
        nodes: b.nodes,
        focus: b.focus.unwrap_or(ROOT),
        targets: b.targets,
    }
}

fn hashed(parent: u64, tag: u64, name: &str, nth: u32) -> u64 {
    let mut h = DefaultHasher::new();
    (parent, tag, name, nth).hash(&mut h);
    h.finish()
}

/// The role AccessKit is told; None: not a node of its own (its children are lifted to
/// its parent).
fn role_of(node: &Node) -> Option<AxRole> {
    if let Some(r) = node.access_details().and_then(|a| a.role) {
        return Some(ax_role(r));
    }
    Some(match node.role()? {
        Role::Group => {
            // A plain layout box (a row, a column) is no node; a named group is.
            node.name()?;
            AxRole::Group
        }
        Role::Label => AxRole::Label,
        Role::Image => AxRole::Image,
        Role::Button => AxRole::Button,
        Role::TextField => match &node.kind {
            Kind::TextField(f) if f.masked => AxRole::PasswordInput,
            Kind::Container(_) => AxRole::MultilineTextInput,
            _ => AxRole::TextInput,
        },
        Role::Switch => AxRole::Switch,
        Role::Slider => AxRole::Slider,
    })
}

fn ax_role(role: AccessRole) -> AxRole {
    match role {
        AccessRole::Heading(_) => AxRole::Heading,
        AccessRole::List => AxRole::List,
        AccessRole::ListItem => AxRole::ListItem,
        AccessRole::ComboBox => AxRole::ComboBox,
        AccessRole::CheckBox => AxRole::CheckBox,
        AccessRole::RadioGroup => AxRole::RadioGroup,
        AccessRole::RadioButton => AxRole::RadioButton,
        AccessRole::Menu => AxRole::Menu,
        AccessRole::MenuItem => AxRole::MenuItem,
        AccessRole::MenuItemRadio => AxRole::MenuItemRadio,
        AccessRole::Tab => AxRole::Tab,
        AccessRole::Dialog => AxRole::Dialog,
        AccessRole::SearchField => AxRole::SearchInput,
    }
}

impl Builder<'_> {
    /// An id not used yet in this tree (a hash collision takes the next salt).
    fn unique(&mut self, mut id: u64) -> u64 {
        while !self.used.insert(id) {
            id = hashed(id, 0x5a17, "", 0);
        }
        id
    }

    fn walk_children(
        &mut self,
        part: usize,
        of: NodeId,
        parent: u64,
        out: &mut Vec<AxId>,
        counts: &mut HashMap<(u64, String), u32>,
        in_pressable: bool,
    ) {
        let ui = self.parts[part].ui;
        let Some(node) = ui.tree().get(of) else {
            return;
        };
        for &child in node.children() {
            self.walk(part, child, parent, out, counts, in_pressable);
        }
    }

    fn walk(
        &mut self,
        part: usize,
        id: NodeId,
        parent: u64,
        out: &mut Vec<AxId>,
        counts: &mut HashMap<(u64, String), u32>,
        in_pressable: bool,
    ) {
        let ui = self.parts[part].ui;
        let tree = ui.tree();
        let Some(node) = tree.get(id) else { return };
        if node.inert {
            return;
        }
        let role = role_of(node)
            // Inside a button made of widgets only what takes input is a node of its own:
            // its labels are its name and description.
            .filter(|_| !in_pressable || node.is_interactive())
            // An empty label says nothing.
            .filter(|r| *r != AxRole::Label || node.name().is_some());
        let pressable = matches!(&node.kind, Kind::Container(c) if c.pressable);
        let Some(role) = role else {
            self.walk_children(part, id, parent, out, counts, in_pressable || pressable);
            return;
        };
        let name = node.name().map(plain).unwrap_or_default();
        let tag = {
            let mut h = DefaultHasher::new();
            std::mem::discriminant(&role).hash(&mut h);
            h.finish()
        };
        let nth = counts.entry((tag, name.clone())).or_insert(0);
        let ax = self.unique(hashed(parent, tag, &name, *nth));
        *nth += 1;
        let mut out_node = AxNode::new(role);
        let mut children = Vec::new();
        self.describe(
            part,
            id,
            node,
            role,
            &name,
            ax,
            &mut out_node,
            &mut children,
        );
        let mut own_counts = HashMap::new();
        // A dropdown's shown value is a label inside it: AT-SPI has no other place for a
        // combo box's text, and a screen reader reads it from there.
        let hides_labels = pressable && role != AxRole::ComboBox;
        self.walk_children(
            part,
            id,
            ax,
            &mut children,
            &mut own_counts,
            in_pressable || hides_labels,
        );
        out_node.set_children(children);
        self.targets.insert(AxId(ax), (part, id));
        if part == self.focus_part && ui.focused() == Some(id) {
            self.focus = Some(AxId(ax));
        }
        self.nodes.push((AxId(ax), out_node));
        out.push(AxId(ax));
    }

    /// The node's properties: name, bounds, states, value and actions (a text field's
    /// text run goes into `children`).
    #[allow(clippy::too_many_arguments)]
    fn describe(
        &mut self,
        part: usize,
        id: NodeId,
        node: &Node,
        role: AxRole,
        name: &str,
        ax: u64,
        out: &mut AxNode,
        children: &mut Vec<AxId>,
    ) {
        let ui = self.parts[part].ui;
        let tree = ui.tree();
        let access = node.access_details();
        let rect = if node.rect().w > 0 && node.rect().h > 0 {
            node.rect()
        } else {
            node.frame()
        };
        out.set_bounds(bounds(rect));
        if role == AxRole::Label {
            // AccessKit reads a label's name from its value.
            out.set_value(name.to_owned());
        } else if !name.is_empty() {
            out.set_label(name.to_owned());
        }
        if node.is_interactive() && (tree.is_disabled(id) || node.is_busy()) {
            out.set_disabled();
        }
        if tree.is_focusable(id) {
            out.add_action(AxAction::Focus);
            out.add_action(AxAction::Click);
        }
        if node.is_interactive() {
            out.add_action(AxAction::ScrollIntoView);
        }
        if let Some(AccessRole::Heading(level)) = access.and_then(|a| a.role) {
            out.set_level(usize::from(level));
        }
        // The description: the app's, else what a button made of widgets shows besides
        // its name, else a list row's second line.
        let description = access
            .and_then(|a| a.description.as_ref())
            .map(plain)
            .or_else(|| match &node.kind {
                Kind::Container(c) if c.pressable && !c.editable && role != AxRole::ComboBox => {
                    let mut said = Vec::new();
                    labels_inside(ui, id, name, &mut said);
                    (!said.is_empty()).then(|| said.join(", "))
                }
                Kind::Button(b) if b.style == ButtonStyle::Row => b.detail.as_ref().map(plain),
                _ => None,
            })
            .filter(|d| !d.is_empty());
        if let Some(d) = description {
            out.set_description(d);
        }
        if let Some(v) = access.and_then(|a| a.value.as_ref()) {
            out.set_value(plain(v));
        }
        if let Some(s) = access.and_then(|a| a.selected) {
            out.set_selected(s);
        }
        // A pressable's on/chosen state: open for a dropdown or a row that opens,
        // selected for a list item, else pressed (a toggle button) or checked.
        let checked = ui.is_on(id);
        let expanded = access
            .and_then(|a| a.expanded)
            .or(checked.filter(|_| role == AxRole::ComboBox));
        if let Some(open) = expanded {
            out.set_expanded(open);
        } else if let Some(on) = checked {
            if role == AxRole::ListItem {
                if access.and_then(|a| a.selected).is_none() {
                    out.set_selected(on);
                }
            } else {
                out.set_toggled(if access.is_some_and(|a| a.mixed) {
                    Toggled::Mixed
                } else if on {
                    Toggled::True
                } else {
                    Toggled::False
                });
            }
        }
        if access.is_some_and(|a| a.opens_menu) {
            out.set_has_popup(HasPopup::Menu);
        }
        if access.is_some_and(|a| a.busy) {
            out.set_busy();
        }
        match &node.kind {
            Kind::Slider(s) => {
                out.set_numeric_value(f64::from(s.value));
                out.set_min_numeric_value(0.0);
                out.set_max_numeric_value(f64::from(s.stops - 1));
                out.set_numeric_value_step(f64::from(s.step));
                if tree.is_focusable(id) {
                    out.add_action(AxAction::Increment);
                    out.add_action(AxAction::Decrement);
                    out.add_action(AxAction::SetValue);
                }
            }
            Kind::TextField(f) => {
                // One run holding the text (a password: one bullet per character, never
                // the text), the caret where typing goes.
                let shown: String = if f.masked {
                    "\u{2022}".repeat(f.text.chars().count())
                } else {
                    f.text.clone()
                };
                let lengths: Vec<u8> = shown.chars().map(|c| c.len_utf8() as u8).collect();
                let count = lengths.len();
                let run = self.unique(hashed(ax, 0x0072_756e, "", 0));
                let mut text = AxNode::new(AxRole::TextRun);
                text.set_bounds(bounds(rect));
                text.set_value(shown.clone());
                text.set_character_lengths(lengths);
                // Words start after a space.
                let mut starts = Vec::new();
                let mut prev_space = true;
                for (i, c) in shown.chars().enumerate() {
                    if prev_space && !c.is_whitespace() && i <= usize::from(u8::MAX) {
                        starts.push(i as u8);
                    }
                    prev_space = c.is_whitespace();
                }
                text.set_word_starts(starts);
                self.nodes.push((AxId(run), text));
                children.push(AxId(run));
                let at = |byte: usize| f.text.get(..byte).map_or(count, |s| s.chars().count());
                let (anchor, focus) = if f.all_selected {
                    (0, count)
                } else if let Some(n) = f.selected_prefix {
                    (0, at(n))
                } else {
                    let c = f.caret.map_or(count, at);
                    (c, c)
                };
                let pos = |character_index| TextPosition {
                    node: AxId(run),
                    character_index,
                };
                out.set_text_selection(TextSelection {
                    anchor: pos(anchor),
                    focus: pos(focus),
                });
                if !f.placeholder.is_empty() {
                    out.set_placeholder(plain(&f.placeholder));
                }
            }
            Kind::Toggle(t) => {
                out.set_toggled(if t.on { Toggled::True } else { Toggled::False });
            }
            _ => {}
        }
    }
}

/// The labels inside a button made of widgets, other than its name (what a Settings row
/// shows besides its title), in reading order; interactive widgets inside are their own
/// nodes and are skipped.
fn labels_inside(ui: &Ui, id: NodeId, name: &str, out: &mut Vec<String>) {
    let tree = ui.tree();
    let Some(node) = tree.get(id) else { return };
    for &child in node.children() {
        let Some(c) = tree.get(child) else { continue };
        if c.inert || c.is_interactive() {
            continue;
        }
        if let Kind::Label(l) = &c.kind {
            let text = plain(&l.text);
            if !text.trim().is_empty() && text != name {
                out.push(text);
            }
        }
        labels_inside(ui, child, name, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Node, Surface, Theme};

    fn page(extra: bool) -> Ui {
        let mut ui = Ui::new(
            Node::column().named("Settings"),
            Theme::dark(),
            Surface::Page,
        );
        let root = ui.root();
        if extra {
            ui.add(root, Node::label("Only sometimes"));
        }
        ui.add(
            root,
            Node::label("Appearance").access_role(AccessRole::Heading(1)),
        );
        let row = ui.add(root, Node::row());
        ui.add(row, Node::label("Dark mode"));
        ui.add(
            row,
            Node::toggle(true)
                .named("Dark mode")
                .description("Use dark colours"),
        );
        ui.add(root, Node::slider(3, 10).named("Blur"));
        let field = ui.add(root, Node::text_field("Password", None).masked());
        ui.set_field_text(field, "hunter2");
        ui.resize(400, 400);
        ui
    }

    fn nodes(ui: &Ui) -> Built {
        let parts = [Part { ui, name: None }];
        build(&Text::from("Settings"), false, &parts, 0)
    }

    fn find<'a>(b: &'a Built, label: &str) -> Option<&'a (AxId, AxNode)> {
        b.nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label) || n.value() == Some(label))
    }

    /// A checkbox that stands for several things says "some", a menu button that it has a
    /// menu and whether it is open, and one at work that it is busy.
    #[test]
    fn some_a_menu_and_at_work_are_said() {
        use crate::controls::{self, Push, Tick, Tone};
        let icons = std::rc::Rc::new(std::cell::RefCell::new(crate::icon::IconLoader::system()));
        let mut ui = page(false);
        let root = ui.root();
        controls::add_checkbox(&mut ui, root, "All", Tick::Some, &icons);
        let menu = Push::new("New", Tone::Plain);
        controls::add_menu_button(&mut ui, root, menu, true, &icons);
        let busy = Push::new("Installing", Tone::Plain).working(true);
        controls::add_push(&mut ui, root, busy);
        ui.resize(400, 600);
        let update = nodes(&ui);
        let named = |name: &str| {
            let mut all = update.nodes.iter().map(|(_, n)| n);
            all.find(|n| n.label() == Some(name)).unwrap()
        };
        assert_eq!(named("All").toggled(), Some(Toggled::Mixed));
        assert_eq!(named("New").has_popup(), Some(HasPopup::Menu));
        assert_eq!(named("New").is_expanded(), Some(true));
        assert!(named("Installing").is_busy() && named("Installing").is_disabled());
    }

    #[test]
    fn roles_states_and_values() {
        let ui = page(false);
        let b = nodes(&ui);
        let (_, heading) = find(&b, "Appearance").unwrap();
        assert_eq!(heading.role(), AxRole::Heading);
        assert_eq!(heading.level(), Some(1));
        let (_, switch) = b
            .nodes
            .iter()
            .find(|(_, n)| n.role() == AxRole::Switch)
            .unwrap();
        assert_eq!(switch.label(), Some("Dark mode"));
        assert_eq!(switch.toggled(), Some(Toggled::True));
        assert_eq!(switch.description(), Some("Use dark colours"));
        assert!(switch.supports_action(AxAction::Click));
        let (_, slider) = find(&b, "Blur").unwrap();
        assert_eq!(slider.numeric_value(), Some(3.0));
        assert_eq!(slider.max_numeric_value(), Some(9.0));
        assert!(slider.supports_action(AxAction::Increment));
        // The layout row is no node: the switch's parent is the window.
        let (_, root) = b.nodes.iter().find(|(id, _)| *id == ROOT).unwrap();
        assert_eq!(root.role(), AxRole::Window);
        assert_eq!(root.children().len(), 5);
    }

    #[test]
    fn a_password_is_only_bullets() {
        let ui = page(false);
        let b = nodes(&ui);
        let (_, field) = b
            .nodes
            .iter()
            .find(|(_, n)| n.role() == AxRole::PasswordInput)
            .unwrap();
        let run = field.children()[0];
        let (_, run) = b.nodes.iter().find(|(id, _)| *id == run).unwrap();
        assert_eq!(run.value(), Some("\u{2022}".repeat(7).as_str()));
        for (_, n) in &b.nodes {
            for s in [n.label(), n.value(), n.description()]
                .into_iter()
                .flatten()
            {
                assert!(!s.contains("hunter2"));
            }
        }
    }

    #[test]
    fn ids_stay_when_a_page_is_built_again() {
        let a = page(false);
        let b = page(true);
        let ids = |ui: &Ui, label: &str| find(&nodes(ui), label).unwrap().0;
        for label in ["Appearance", "Dark mode", "Blur"] {
            assert_eq!(ids(&a, label), ids(&b, label), "{label}");
        }
        // Every id once.
        let built = nodes(&b);
        let unique: HashSet<_> = built.nodes.iter().map(|(id, _)| *id).collect();
        assert_eq!(unique.len(), built.nodes.len());
    }

    #[test]
    fn actions_are_keys() {
        let mut ui = page(false);
        let b = nodes(&ui);
        let (switch, _) = *b
            .nodes
            .iter()
            .find(|(_, n)| n.role() == AxRole::Switch)
            .unwrap();
        let (slider, _) = *find(&b, "Blur").unwrap();
        let name = Text::from("Settings");
        let request = |action, target, data| ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: target,
            data,
        };
        let parts = [Part {
            ui: &ui,
            name: None,
        }];
        let click = plan(&request(AxAction::Click, switch, None), &name, &parts).unwrap();
        assert!(click.focus);
        assert_eq!(click.keys, vec![Key::Enter]);
        let set = plan(
            &request(
                AxAction::SetValue,
                slider,
                Some(ActionData::NumericValue(1.0)),
            ),
            &name,
            &parts,
        )
        .unwrap();
        assert_eq!(set.keys, vec![Key::Left, Key::Left]);
        apply(&mut ui, &click);
        assert_eq!(ui.focused(), Some(click.node));
        // Unknown ids do nothing.
        assert!(
            plan(
                &request(AxAction::Click, AxId(7), None),
                &name,
                &[Part {
                    ui: &ui,
                    name: None
                }]
            )
            .is_none()
        );
    }
}
