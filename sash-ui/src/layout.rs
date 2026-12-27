// SPDX-License-Identifier: Apache-2.0

//! Layout in integer logical pixels: row, column and stack.
//!
//! Content sizes are computed bottom-up once, then rectangles top-down. On a row's or
//! column's main axis, fixed and content-sized children take their size and flex
//! children share what is left by weight: each gets the floor of its share and the
//! remaining pixels go one at a time to the first flex children, so the children and
//! the spacing cover the inner space exactly whenever one child is flexible and the
//! rest fits. A child's frame is cut to its parent's inner width (a label gets its
//! ellipsis), never its height: a child that does not fit keeps its height and gets a
//! clip, the part of it that shows, so it is drawn cut, not squashed or piled at its
//! parent's edge. A scroll container (`Node::scrolls`) lays its children out at their
//! own height, moved up by its offset, and clips them to itself. What shows of every
//! node (`Node::rect`) lies inside its parent's, so nothing shows outside its parent
//! even when the content does not fit; the one exception is a node that asks to reach
//! past its place, left and right (`Node::bleed`).

use std::collections::HashMap;

use crate::{
    geometry::Rect,
    tree::{Align, Axis, BUTTON_PADDING, ICON_GAP, Insets, Kind, Node, NodeId, Size, Tree},
};

/// Measures a label or button text: (width, height), logical pixels, rounded up.
pub(crate) type Measure<'a> = dyn FnMut(NodeId, &Node) -> (i32, i32) + 'a;

/// The root's natural size: what its content takes (logical pixels).
/// The size `id`'s content takes, whatever the area (logical pixels).
pub(crate) fn natural_size_of(tree: &Tree, id: NodeId, measure: &mut Measure) -> (i32, i32) {
    let mut content = HashMap::new();
    let (w, h) = content_size(tree, id, measure, &mut content);
    let node = tree.get(id);
    (
        node.map_or(w, |n| fixed_or(n.width, w)),
        node.map_or(h, |n| fixed_or(n.height, h)),
    )
}

pub(crate) fn natural_size(tree: &Tree, measure: &mut Measure) -> (i32, i32) {
    let mut content = HashMap::new();
    let root = tree.root();
    let (w, h) = content_size(tree, root, measure, &mut content);
    let node = tree.get(root);
    (
        node.map_or(w, |n| fixed_or(n.width, w)),
        node.map_or(h, |n| fixed_or(n.height, h)),
    )
}

/// Lays out the tree into `area`.
pub(crate) fn layout(tree: &mut Tree, area: Rect, measure: &mut Measure) {
    let mut content = HashMap::new();
    let root = tree.root();
    content_size(tree, root, measure, &mut content);
    tree.scroll_max.clear();
    place(tree, root, area, Clip::default(), &content);
    // Offsets of scroll containers no longer in the tree are forgotten.
    let live = std::mem::take(&mut tree.scroll_max);
    tree.scrolls.retain(|k, _| live.contains_key(k));
    tree.rows.retain(|k, _| live.contains_key(k));
    tree.scroll_max = live;
}

fn content_size(
    tree: &Tree,
    id: NodeId,
    measure: &mut Measure,
    out: &mut HashMap<NodeId, (i32, i32)>,
) -> (i32, i32) {
    let Some(node) = tree.get(id) else {
        return (0, 0);
    };
    let size = match &node.kind {
        Kind::Label(_) => measure(id, node),
        Kind::Separator => (1, 1),
        Kind::TextField(_) => (0, crate::tree::FIELD_HEIGHT),
        Kind::Toggle(_) => crate::tree::TOGGLE,
        Kind::Slider(_) => (crate::tree::SLIDER_KNOB * 4, crate::tree::SLIDER_KNOB),
        Kind::Icon(i) => (i.size.max(0), i.size.max(0)),
        Kind::Button(b) => {
            let icon = b.icon.as_ref().map_or(0, |i| i.size.max(0));
            if b.label.is_none() {
                (icon + 2 * BUTTON_PADDING, icon)
            } else {
                let (w, h) = measure(id, node);
                let gap = if icon > 0 { icon + ICON_GAP } else { 0 };
                (2 * BUTTON_PADDING + gap + w, h.max(icon))
            }
        }
        Kind::Container(c) => {
            let mut main = 0;
            let mut cross = 0;
            let children = node.children.clone();
            let mut i = 0;
            for &child in &children {
                let (cw, ch) = content_size(tree, child, measure, out);
                let Some(cn) = tree.get(child) else { continue };
                // A placed child takes no room.
                if cn.at.is_some() {
                    continue;
                }
                i += 1;
                let i = i - 1;
                let w = (fixed_or(cn.width, cw) - cn.bleed.0 - cn.bleed.1).max(0);
                let h = fixed_or(cn.height, ch);
                match c.axis {
                    Some(Axis::Horizontal) => {
                        main += w + if i > 0 { c.spacing } else { 0 };
                        cross = cross.max(h);
                    }
                    Some(Axis::Vertical) => {
                        main += h + if i > 0 { c.spacing } else { 0 };
                        cross = cross.max(w);
                    }
                    None => {
                        main = main.max(w);
                        cross = cross.max(h);
                    }
                }
            }
            let p = c.padding;
            match c.axis {
                Some(Axis::Vertical) => (cross + p.left + p.right, main + p.top + p.bottom),
                _ => (main + p.left + p.right, cross + p.top + p.bottom),
            }
        }
    };
    let size = (size.0.max(0), size.1.max(0));
    out.insert(id, size);
    size
}

/// A size for measuring: fixed, else the content (flex counts as its content).
fn fixed_or(size: Size, content: i32) -> i32 {
    match size {
        Size::Fixed(v) => v.max(0),
        Size::Content | Size::Flex(_) => content,
    }
}

fn inner(rect: Rect, p: Insets) -> Rect {
    Rect::new(
        rect.x + p.left,
        rect.y + p.top,
        (rect.w - p.left - p.right).max(0),
        (rect.h - p.top - p.bottom).max(0),
    )
}

/// Places a child of `size` on a cross axis of length `space` starting at `start`.
fn cross(size: Size, content: i32, align: Align, start: i32, space: i32) -> (i32, i32) {
    let len = match size {
        Size::Fixed(v) => v.max(0),
        Size::Flex(_) => space,
        Size::Content if align == Align::Stretch => space,
        Size::Content => content,
    };
    // A child longer than the space is centred on it, whatever the alignment, so a
    // label a pixel taller than its row keeps its text where it was when children were
    // squashed to their parent.
    let offset = match align {
        _ if len > space => (space - len) / 2,
        Align::Start | Align::Stretch => 0,
        Align::Center => (space - len) / 2,
        Align::End => space - len,
    };
    (start + offset, len)
}

/// What a node's drawing is confined to: what shows of the scroll container it is in, and
/// what of its parents in there it did not fit in (that part scrolls with it).
#[derive(Clone, Copy, Default)]
struct Clip {
    port: Option<(NodeId, Rect)>,
    inner: Option<Rect>,
    /// What sticks that it is in (`Node::sticks`).
    stuck: Option<NodeId>,
}

impl Clip {
    fn whole(&self) -> Option<Rect> {
        match (self.port, self.inner) {
            (Some((_, port)), Some(inner)) => Some(cut(inner, port)),
            (Some((_, port)), None) => Some(port),
            (None, inner) => inner,
        }
    }
}

fn place(
    tree: &mut Tree,
    id: NodeId,
    frame: Rect,
    clip: Clip,
    content: &HashMap<NodeId, (i32, i32)>,
) {
    let Some(node) = tree.get_mut(id) else { return };
    node.frame = frame;
    node.clip = clip.whole();
    node.port = clip.port.map(|(id, _)| id);
    node.port_clip = clip.inner;
    node.stuck_in = clip.stuck;
    node.pin = None;
    let shown = node.clip.map_or(frame, |c| cut(frame, c));
    node.rect = shown;
    let Kind::Container(c) = &node.kind else {
        return;
    };
    let (axis, spacing, align, padding, scroll) = (c.axis, c.spacing, c.align, c.padding, c.scroll);
    let children = node.children.clone();
    // A scroll container lays its content out at its own height (at least its frame's),
    // moved up by the offset, and its children show only inside what shows of it.
    let (laid, inner_clip) = match scroll {
        Some(key) => {
            let tall = content.get(&id).map_or(0, |c| c.1).max(frame.h);
            // A list goes as far as its rows say, whichever of them are built.
            let max = tree.rows.get(key).map_or(tall - frame.h, |r| r.max());
            let offset = tree.scrolls.get(key).copied().unwrap_or(0).clamp(0, max);
            if offset == 0 {
                tree.scrolls.remove(key);
            } else {
                tree.scrolls.insert(key, offset);
            }
            tree.scroll_max.insert(key, max);
            (
                Rect::new(frame.x, frame.y - offset, frame.w, tall),
                Clip {
                    port: Some((id, shown)),
                    inner: None,
                    stuck: None,
                },
            )
        }
        None => (frame, clip),
    };
    let area = inner(laid, padding);
    // Placed children (`Node::at`) are laid out last, at their own size.
    let (placed, children): (Vec<NodeId>, Vec<NodeId>) = children
        .into_iter()
        .partition(|&child| tree.get(child).is_some_and(|n| n.at.is_some()));
    let sizes: Vec<(Size, Size, (i32, i32))> = children
        .iter()
        .map(|&child| {
            let n = tree.get(child).expect("a child of a live node is live");
            // What it reaches past its place takes no room there.
            let (cw, ch) = content[&child];
            let past = n.bleed.0 + n.bleed.1;
            let width = match n.width {
                Size::Fixed(v) => Size::Fixed((v - past).max(0)),
                w => w,
            };
            (width, n.height, ((cw - past).max(0), ch))
        })
        .collect();

    let mut rects = Vec::with_capacity(children.len());
    match axis {
        None => {
            for &(w, h, (cw, ch)) in &sizes {
                let (x, width) = cross(w, cw, align, area.x, area.w);
                let (y, height) = cross(h, ch, align, area.y, area.h);
                rects.push(Rect::new(x, y, width, height));
            }
        }
        Some(axis) => {
            let horizontal = axis == Axis::Horizontal;
            let (start, space) = if horizontal {
                (area.x, area.w)
            } else {
                (area.y, area.h)
            };
            let main = |&(w, h, (cw, ch)): &(Size, Size, (i32, i32))| {
                if horizontal { (w, cw) } else { (h, ch) }
            };
            let gaps = spacing * (children.len() as i32 - 1).max(0);
            let used: i32 = sizes
                .iter()
                .map(|s| match main(s) {
                    (Size::Fixed(v), _) => v.max(0),
                    (Size::Content, c) => c,
                    (Size::Flex(_), _) => 0,
                })
                .sum::<i32>()
                + gaps;
            let left = (space - used).max(0);
            let weights: u32 = sizes
                .iter()
                .map(|s| match main(s) {
                    (Size::Flex(w), _) => u32::from(w),
                    _ => 0,
                })
                .sum();
            let mut shares: Vec<i32> = sizes
                .iter()
                .map(|s| match main(s) {
                    (Size::Flex(w), _) if weights > 0 => {
                        (i64::from(left) * i64::from(w) / i64::from(weights)) as i32
                    }
                    _ => 0,
                })
                .collect();
            let mut rest = if weights > 0 {
                left - shares.iter().sum::<i32>()
            } else {
                0
            };
            for (i, s) in sizes.iter().enumerate() {
                if rest == 0 {
                    break;
                }
                if matches!(main(s), (Size::Flex(w), _) if w > 0) {
                    shares[i] += 1;
                    rest -= 1;
                }
            }
            let mut pos = start;
            for (i, s) in sizes.iter().enumerate() {
                let len = match main(s) {
                    (Size::Fixed(v), _) => v.max(0),
                    (Size::Content, c) => c,
                    (Size::Flex(_), _) => shares[i],
                };
                let (cs, cc) = if horizontal {
                    (s.1, s.2.1)
                } else {
                    (s.0, s.2.0)
                };
                let rect = if horizontal {
                    let (y, h) = cross(cs, cc, align, area.y, area.h);
                    Rect::new(pos, y, len, h)
                } else {
                    let (x, w) = cross(cs, cc, align, area.x, area.w);
                    Rect::new(x, pos, w, len)
                };
                rects.push(rect);
                pos += len + spacing;
            }
        }
    }
    for (&child, rect) in children.iter().zip(rects) {
        let past = tree.get(child).map_or((0, 0), |n| n.bleed);
        let wider = |r: Rect| Rect::new(r.x - past.0, r.y, r.w + past.0 + past.1, r.h);
        let around = Clip {
            inner: inner_clip.inner.map(wider),
            ..inner_clip
        };
        let (frame, clip) = fit(wider(rect), wider(area), around, scroll.is_some());
        place(tree, child, frame, clip, content);
    }
    for child in placed {
        let Some(n) = tree.get(child) else { continue };
        let (x, y) = n.at.unwrap_or_default();
        let (cw, ch) = content[&child];
        if let Some((until, (port, _))) = n.sticks.zip(inner_clip.port) {
            let h = fixed_or(n.height, ch);
            let top = tree.get(port).map_or(0, |p| p.frame.y);
            let offset = tree.offset_of(port);
            let start = area.y + y + offset - top;
            let pin = (start, start + (until - h).max(0));
            let rect = Rect::new(area.x, top + stuck_at(pin, offset as f32) as i32, area.w, h);
            let clip = Clip {
                inner: None,
                stuck: Some(child),
                ..inner_clip
            };
            place(tree, child, rect, clip, content);
            if let Some(n) = tree.get_mut(child) {
                n.pin = Some(pin);
            }
            continue;
        }
        let rect = Rect::new(
            area.x + x,
            area.y + y,
            fixed_or(n.width, cw),
            fixed_or(n.height, ch),
        );
        let (frame, clip) = fit(rect, area, inner_clip, scroll.is_some());
        place(tree, child, frame, clip, content);
    }
}

/// How far below the top of its scroll container something that sticks is, at `offset`: at
/// its place, at the top, or pushed out over it.
pub(crate) fn stuck_at((start, end): (i32, i32), offset: f32) -> f32 {
    (start as f32 - offset).max((end as f32 - offset).min(0.0))
}

/// A child's frame and clip from the rectangle its parent gave it in `area` (the
/// parent's inner rectangle): the frame is cut to the area's width only; a child that
/// does not lie inside the area (or sits in a scroll container) is clipped to the area
/// within the parent's own clip.
fn fit(rect: Rect, area: Rect, clip: Clip, scrolled: bool) -> (Rect, Clip) {
    let wide = cut(rect, Rect::new(area.x, rect.y, area.w, rect.h.max(0)));
    let frame = Rect::new(wide.x, rect.y, wide.w, rect.h.max(0));
    let fits = frame.w == rect.w.max(0) && frame.y >= area.y && frame.y + frame.h <= area.bottom();
    if fits && !scrolled {
        return (frame, clip);
    }
    let inner = Some(clip.inner.map_or(area, |c| cut(area, c)));
    (frame, Clip { inner, ..clip })
}

/// `rect` cut to `area`, each axis on its own (a child with no height keeps its width).
fn cut(rect: Rect, area: Rect) -> Rect {
    let span = |start: i32, len: i32, lo: i32, hi: i32| {
        let a = start.clamp(lo, hi);
        let b = (start + len.max(0)).clamp(lo, hi);
        (a, b - a)
    };
    let (x, w) = span(rect.x, rect.w, area.x, area.right());
    let (y, h) = span(rect.y, rect.h, area.y, area.bottom());
    Rect::new(x, y, w, h)
}
