//! Pure operations on a workspace's split tree (`src/renderer/layout/tree.ts`).

use std::collections::HashSet;
use wraithgrid_i18n::t;

use crate::config::LayoutNode;
use crate::types::SplitDir;

/// A leaf: a pane or an empty slot.
#[derive(Clone, Debug, PartialEq)]
pub enum Leaf {
    Pane(String),
    Empty(String),
}

/// Leaves (panes and empty slots) in reading order.
pub fn leaves(node: Option<&LayoutNode>) -> Vec<Leaf> {
    let mut out = Vec::new();
    fn walk(n: &LayoutNode, out: &mut Vec<Leaf>) {
        match n {
            LayoutNode::Pane { pane_id, .. } => out.push(Leaf::Pane(pane_id.clone())),
            LayoutNode::Empty { slot_id } => out.push(Leaf::Empty(slot_id.clone())),
            LayoutNode::Split { children, .. } => children.iter().for_each(|c| walk(c, out)),
        }
    }
    if let Some(n) = node {
        walk(n, &mut out);
    }
    out
}

/// The panes on screen: each place's shown tab. [`tab_ids`] has the tabs behind them too.
pub fn pane_ids(node: Option<&LayoutNode>) -> Vec<String> {
    leaves(node)
        .into_iter()
        .filter_map(|l| {
            if let Leaf::Pane(id) = l {
                Some(id)
            } else {
                None
            }
        })
        .collect()
}

pub fn empty_slot_ids(node: Option<&LayoutNode>) -> Vec<String> {
    leaves(node)
        .into_iter()
        .filter_map(|l| {
            if let Leaf::Empty(id) = l {
                Some(id)
            } else {
                None
            }
        })
        .collect()
}

/// Scales sizes so they sum to 100, falling back to equal shares.
pub fn normalize_sizes(sizes: &[f64], count: usize) -> Vec<f64> {
    let valid = sizes.len() == count && sizes.iter().all(|s| s.is_finite() && *s > 0.0);
    if !valid {
        return vec![100.0 / count as f64; count];
    }
    let total: f64 = sizes.iter().sum();
    sizes.iter().map(|s| s / total * 100.0).collect()
}

pub fn split(dir: SplitDir, children: Vec<LayoutNode>, sizes: &[f64]) -> LayoutNode {
    let sizes = normalize_sizes(sizes, children.len());
    LayoutNode::Split {
        dir,
        sizes,
        children,
    }
}

fn pane(id: &str) -> LayoutNode {
    LayoutNode::Pane {
        pane_id: id.into(),
        tabs: vec![],
    }
}

/// A place showing `shown`, with `tabs`: each once, `shown` among them, none when it is alone.
pub fn group(shown: String, tabs: Vec<String>) -> LayoutNode {
    let mut seen = HashSet::new();
    let mut tabs: Vec<String> = tabs
        .into_iter()
        .filter(|t| seen.insert(t.clone()))
        .collect();
    if !seen.contains(&shown) {
        tabs.insert(0, shown.clone());
    }
    if tabs.len() < 2 {
        tabs.clear();
    }
    LayoutNode::Pane {
        pane_id: shown,
        tabs,
    }
}

/// A place's tabs in order: at least the shown one; none for a split or an empty slot.
pub fn tabs_in(leaf: &LayoutNode) -> Vec<String> {
    match leaf {
        LayoutNode::Pane { pane_id, tabs } if tabs.is_empty() => vec![pane_id.clone()],
        LayoutNode::Pane { tabs, .. } => tabs.clone(),
        _ => vec![],
    }
}

/// The places with tabs, in reading order.
pub fn groups(node: Option<&LayoutNode>) -> Vec<&LayoutNode> {
    fn walk<'a>(n: &'a LayoutNode, out: &mut Vec<&'a LayoutNode>) {
        match n {
            LayoutNode::Pane { .. } => out.push(n),
            LayoutNode::Empty { .. } => {}
            LayoutNode::Split { children, .. } => children.iter().for_each(|c| walk(c, out)),
        }
    }
    let mut out = vec![];
    if let Some(n) = node {
        walk(n, &mut out);
    }
    out
}

/// Every tab of every place, shown or behind.
pub fn tab_ids(node: Option<&LayoutNode>) -> Vec<String> {
    groups(node).into_iter().flat_map(tabs_in).collect()
}

/// The tabs of the place that has `pane_id`.
pub fn tabs_with(node: Option<&LayoutNode>, pane_id: &str) -> Option<Vec<String>> {
    (groups(node).into_iter().map(tabs_in)).find(|t| t.iter().any(|x| x == pane_id))
}

fn has(leaf: &LayoutNode, id: &str) -> bool {
    matches!(leaf, LayoutNode::Pane { pane_id, tabs } if pane_id == id || tabs.iter().any(|t| t == id))
}

/// Drops leaves and tabs `keep` rejects, removes duplicate panes, collapses splits with a single
/// child and repairs sizes. None when nothing is left.
pub fn prune(node: Option<&LayoutNode>, keep: &dyn Fn(&Leaf) -> bool) -> Option<LayoutNode> {
    fn walk(
        n: &LayoutNode,
        keep: &dyn Fn(&Leaf) -> bool,
        seen: &mut HashSet<String>,
    ) -> Option<LayoutNode> {
        match n {
            LayoutNode::Pane { pane_id, .. } => {
                let all = tabs_in(n);
                let at = all.iter().position(|t| t == pane_id).unwrap_or(0);
                let kept: Vec<(usize, String)> = (all.into_iter().enumerate())
                    .filter(|(_, t)| !seen.contains(t) && keep(&Leaf::Pane(t.clone())))
                    .collect();
                seen.extend(kept.iter().map(|(_, t)| t.clone()));
                // The shown one goes: the tab after it shows, else the last.
                let shown = (kept.iter().find(|(i, _)| *i >= at)).or(kept.last())?;
                Some(group(
                    shown.1.clone(),
                    kept.iter().map(|(_, t)| t.clone()).collect(),
                ))
            }
            LayoutNode::Empty { slot_id } => keep(&Leaf::Empty(slot_id.clone())).then(|| n.clone()),
            LayoutNode::Split {
                dir,
                sizes,
                children,
            } => {
                let kept: Vec<(LayoutNode, f64)> = children
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| {
                        walk(c, keep, seen).map(|w| (w, sizes.get(i).copied().unwrap_or(0.0)))
                    })
                    .collect();
                match kept.len() {
                    0 => None,
                    1 => Some(kept.into_iter().next().unwrap().0),
                    _ => {
                        let (kids, sz): (Vec<_>, Vec<_>) = kept.into_iter().unzip();
                        Some(split(*dir, kids, &sz))
                    }
                }
            }
        }
    }
    node.and_then(|n| walk(n, keep, &mut HashSet::new()))
}

/// Keeps only panes the workspace still has.
pub fn normalize_layout(node: Option<&LayoutNode>, valid: &[String]) -> Option<LayoutNode> {
    prune(node, &|l| match l {
        Leaf::Empty(_) => true,
        Leaf::Pane(id) => valid.contains(id),
    })
}

pub fn remove_pane(node: Option<&LayoutNode>, pane_id: &str) -> Option<LayoutNode> {
    prune(node, &|l| l != &Leaf::Pane(pane_id.into()))
}

fn map_leaves(node: &LayoutNode, f: &dyn Fn(&LayoutNode) -> LayoutNode) -> LayoutNode {
    match node {
        LayoutNode::Split {
            dir,
            sizes,
            children,
        } => LayoutNode::Split {
            dir: *dir,
            sizes: sizes.clone(),
            children: children.iter().map(|c| map_leaves(c, f)).collect(),
        },
        leaf => f(leaf),
    }
}

pub fn fill_slot(node: &LayoutNode, slot: &str, pane_id: &str) -> LayoutNode {
    fill(node, slot, &pane(pane_id))
}

fn fill(node: &LayoutNode, slot: &str, new: &LayoutNode) -> LayoutNode {
    map_leaves(node, &|l| match l {
        LayoutNode::Empty { slot_id } if slot_id == slot => new.clone(),
        other => other.clone(),
    })
}

/// The places `a` and `b` are in change places, with their tabs.
pub fn swap_panes(node: &LayoutNode, a: &str, b: &str) -> LayoutNode {
    let all = groups(Some(node));
    let of = |id: &str| all.iter().find(|g| has(g, id)).map(|g| (*g).clone());
    let (Some(ga), Some(gb)) = (of(a), of(b)) else {
        return node.clone();
    };
    map_leaves(node, &|l| match l {
        l if has(l, a) => gb.clone(),
        l if has(l, b) => ga.clone(),
        other => other.clone(),
    })
}

/// `new` stands where `old` stood and the other way round, as shown ones and among the tabs.
/// In one place only their order changes; what shows there stays.
pub fn swap_ids(node: &LayoutNode, old: &str, new: &str) -> LayoutNode {
    let other = |id: &String| match id {
        x if x == old => new.to_string(),
        x if x == new => old.to_string(),
        x => x.clone(),
    };
    map_leaves(node, &|l| match l {
        LayoutNode::Pane { pane_id, .. } => {
            let tabs = tabs_in(l).iter().map(other).collect();
            let shown = if has(l, old) && has(l, new) {
                pane_id.clone()
            } else {
                other(pane_id)
            };
            group(shown, tabs)
        }
        l => l.clone(),
    })
}

/// Shows `id`'s tab in its place.
pub fn show_tab(node: &LayoutNode, id: &str) -> LayoutNode {
    map_leaves(node, &|l| {
        if has(l, id) {
            group(id.into(), tabs_in(l))
        } else {
            l.clone()
        }
    })
}

/// Puts `id` among the tabs of the place that has `target`, at `at` (None: the end), shown.
/// It leaves the place it was in; that one goes when it was its only tab.
pub fn move_tab(node: &LayoutNode, id: &str, target: &str, at: Option<usize>) -> LayoutNode {
    let Some(tabs) = tabs_with(Some(node), target) else {
        return node.clone();
    };
    let mut tabs: Vec<String> = tabs.into_iter().filter(|t| t != id).collect();
    // `target` is the moved tab itself: another of its place stands for it.
    let Some(anchor) = tabs.iter().find(|t| *t == target).or(tabs.first()).cloned() else {
        return node.clone();
    };
    tabs.insert(at.unwrap_or(tabs.len()).min(tabs.len()), id.into());
    let Some(rest) = remove_pane(Some(node), id) else {
        return node.clone();
    };
    map_leaves(&rest, &|l| {
        if has(l, &anchor) {
            group(id.into(), tabs.clone())
        } else {
            l.clone()
        }
    })
}

/// Takes `id` out of its place and puts it beside the one that has `target`, before or after
/// it. The only tab of a place can't be split off from itself.
pub fn split_tab(
    node: &LayoutNode,
    id: &str,
    target: &str,
    dir: SplitDir,
    before: bool,
) -> LayoutNode {
    let Some(tabs) = tabs_with(Some(node), target) else {
        return node.clone();
    };
    let Some(anchor) = (tabs.iter().find(|t| *t == target && *t != id))
        .or(tabs.iter().find(|t| *t != id))
        .cloned()
    else {
        return node.clone();
    };
    match remove_pane(Some(node), id) {
        Some(rest) => split_beside(&rest, &anchor, &pane(id), dir, before),
        None => node.clone(),
    }
}

/// An empty slot beside the place that has `target`: where a chat can be opened next to it.
pub fn split_empty(node: &LayoutNode, target: &str, slot_id: String, dir: SplitDir) -> LayoutNode {
    split_beside(node, target, &LayoutNode::Empty { slot_id }, dir, false)
}

/// Takes `id` out of its place and into the empty slot `slot`.
pub fn tab_to_slot(node: &LayoutNode, id: &str, slot: &str) -> LayoutNode {
    match remove_pane(Some(node), id) {
        Some(rest) => fill_slot(&rest, slot, id),
        None => node.clone(),
    }
}

/// Puts `new_id` next to `target`. When the target already sits in a split of the same
/// direction the new pane becomes a sibling (sharing the target's space); otherwise the
/// target leaf becomes a two-way split.
pub fn split_pane(node: &LayoutNode, target: &str, new_id: &str, dir: SplitDir) -> LayoutNode {
    split_beside(node, target, &pane(new_id), dir, false)
}

fn split_beside(
    node: &LayoutNode,
    target: &str,
    new: &LayoutNode,
    dir: SplitDir,
    before: bool,
) -> LayoutNode {
    match node {
        l if has(l, target) => {
            let kids = if before {
                vec![new.clone(), l.clone()]
            } else {
                vec![l.clone(), new.clone()]
            };
            split(dir, kids, &[])
        }
        LayoutNode::Split {
            dir: d,
            sizes,
            children,
        } => match children.iter().position(|c| has(c, target)) {
            Some(i) if *d == dir => {
                let mut kids = children.clone();
                let mut sz = sizes.clone();
                let half = sz.get(i).copied().unwrap_or(0.0) / 2.0;
                kids.insert(if before { i } else { i + 1 }, new.clone());
                sz.splice(i..i + 1, [half, half]);
                split(dir, kids, &sz)
            }
            _ => LayoutNode::Split {
                dir: *d,
                sizes: sizes.clone(),
                children: children
                    .iter()
                    .map(|c| split_beside(c, target, new, dir, before))
                    .collect(),
            },
        },
        other => other.clone(),
    }
}

/// Stores a split's sizes after the user drags a divider.
pub fn set_sizes_at(node: &LayoutNode, path: &[usize], new_sizes: &[f64]) -> LayoutNode {
    match (node, path.split_first()) {
        (LayoutNode::Split { dir, children, .. }, None) if new_sizes.len() == children.len() => {
            LayoutNode::Split {
                dir: *dir,
                sizes: normalize_sizes(new_sizes, children.len()),
                children: children.clone(),
            }
        }
        (
            LayoutNode::Split {
                dir,
                sizes,
                children,
            },
            Some((head, rest)),
        ) => LayoutNode::Split {
            dir: *dir,
            sizes: sizes.clone(),
            children: children
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    if i == *head {
                        set_sizes_at(c, rest, new_sizes)
                    } else {
                        c.clone()
                    }
                })
                .collect(),
        },
        _ => node.clone(),
    }
}

/// An even grid for any number of panes: 1, 2 and 3 in one row, 4 as 2×2, more as two
/// rows (8 → 4×2).
pub fn auto_grid(ids: &[String]) -> Option<LayoutNode> {
    grid_of(ids.iter().map(|id| pane(id)).collect())
}

/// [`auto_grid`] of places that may have tabs.
fn grid_of(cells: Vec<LayoutNode>) -> Option<LayoutNode> {
    match cells.len() {
        0 => None,
        1 => cells.into_iter().next(),
        2 | 3 => Some(split(SplitDir::Row, cells, &[])),
        n => {
            let per_row = n.div_ceil(2);
            let rows = [cells[..per_row].to_vec(), cells[per_row..].to_vec()]
                .into_iter()
                .map(|r| {
                    if r.len() == 1 {
                        r.into_iter().next().unwrap()
                    } else {
                        split(SplitDir::Row, r, &[])
                    }
                })
                .collect();
            Some(split(SplitDir::Col, rows, &[]))
        }
    }
}

/// Changes whenever the tree's shape changes, but not when only sizes change.
pub fn shape_key(n: &LayoutNode) -> String {
    match n {
        LayoutNode::Pane { pane_id, .. } => format!("p-{pane_id}"),
        LayoutNode::Empty { slot_id } => format!("e-{slot_id}"),
        LayoutNode::Split { dir, children, .. } => {
            format!(
                "{dir}({})",
                children.iter().map(shape_key).collect::<Vec<_>>().join(",")
            )
        }
    }
}

/// True when the tree has the shape `auto_grid` would give its panes (sizes aside).
pub fn is_regular_grid(node: Option<&LayoutNode>) -> bool {
    let Some(n) = node else { return false };
    if !empty_slot_ids(node).is_empty() {
        return false;
    }
    auto_grid(&pane_ids(node)).is_some_and(|g| shape_key(&g) == shape_key(n))
}

/// Where a new pane goes: the requested empty slot, else the first empty slot; a regular
/// grid is re-arranged to stay regular; a custom tree splits the target pane.
pub fn place_new_pane(
    node: Option<&LayoutNode>,
    pane_id: &str,
    slot: Option<&str>,
    target: Option<&str>,
    dir: SplitDir,
) -> LayoutNode {
    place_group(node, &pane(pane_id), slot, target, dir)
}

/// [`place_new_pane`] of a place with its tabs.
pub fn place_group(
    node: Option<&LayoutNode>,
    new: &LayoutNode,
    slot: Option<&str>,
    target: Option<&str>,
    dir: SplitDir,
) -> LayoutNode {
    let Some(n) = node else { return new.clone() };
    let slots = empty_slot_ids(node);
    if let Some(s) = slot.filter(|s| slots.iter().any(|x| x == s)) {
        return fill(n, s, new);
    }
    if let Some(first) = slots.first() {
        return fill(n, first, new);
    }
    let visible = pane_ids(node);
    if visible.is_empty() {
        return new.clone();
    }
    if is_regular_grid(node) {
        let mut cells: Vec<LayoutNode> = groups(node).into_iter().cloned().collect();
        cells.push(new.clone());
        return grid_of(cells).unwrap();
    }
    let target = target
        .filter(|t| groups(node).iter().any(|g| has(g, t)))
        .map(String::from)
        .unwrap_or_else(|| visible.last().unwrap().clone());
    split_beside(n, &target, new, dir, false)
}

/// Where a chat that is opened goes: its tab when it has one, else the requested empty slot,
/// else the first empty slot, else a new last tab where `target` is (else in the first place).
pub fn open_tab(
    node: Option<&LayoutNode>,
    id: &str,
    slot: Option<&str>,
    target: Option<&str>,
) -> LayoutNode {
    let Some(n) = node else { return pane(id) };
    if tab_ids(node).iter().any(|t| t == id) {
        return show_tab(n, id);
    }
    let slots = empty_slot_ids(node);
    let slot = (slots.iter().find(|s| Some(s.as_str()) == slot)).or(slots.first());
    if let Some(s) = slot {
        return fill_slot(n, s, id);
    }
    let all = groups(node);
    let place = (all.iter().find(|g| target.is_some_and(|t| has(g, t)))).or(all.first());
    match place.and_then(|g| tabs_in(g).into_iter().next()) {
        Some(anchor) => map_leaves(n, &|l| {
            if has(l, &anchor) {
                let mut tabs = tabs_in(l);
                tabs.push(id.into());
                group(id.into(), tabs)
            } else {
                l.clone()
            }
        }),
        None => pane(id),
    }
}

/// What a workspace shows: its saved tree without stale panes, or an even grid of its panes.
pub fn shown_layout(saved: Option<&LayoutNode>, pane_ids: &[String]) -> Option<LayoutNode> {
    normalize_layout(saved, pane_ids).or_else(|| auto_grid(pane_ids))
}

/// The layout presets (`PRESETS`): 1 pane, 2 side by side, 2×2, 3 columns, 3×2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    One,
    Two,
    Four,
    Three,
    Six,
}

impl Preset {
    pub const ALL: [Preset; 5] = [
        Preset::One,
        Preset::Two,
        Preset::Four,
        Preset::Three,
        Preset::Six,
    ];

    pub fn slots(self) -> usize {
        match self {
            Preset::One => 1,
            Preset::Two => 2,
            Preset::Four => 4,
            Preset::Three => 3,
            Preset::Six => 6,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Preset::One => t!("1 pane"),
            Preset::Two => t!("2 side by side"),
            Preset::Four => t!("2×2 grid"),
            Preset::Three => t!("3 columns"),
            Preset::Six => t!("3×2 grid"),
        }
    }
}

/// A preset made of what there is: the places keep their tabs. With fewer places than before
/// the last takes the others' tabs; with more, tabs come forward into places of their own,
/// then the project's `hidden` panes, and what is left are empty "New pane here" slots.
pub fn build_preset(
    preset: Preset,
    node: Option<&LayoutNode>,
    hidden: &[String],
    mut new_slot_id: impl FnMut() -> String,
) -> LayoutNode {
    let mut cells: Vec<LayoutNode> = groups(node).into_iter().cloned().collect();
    while cells.len() > preset.slots() {
        let gone = cells.pop().unwrap();
        if let Some(LayoutNode::Pane { pane_id, tabs }) = cells.last_mut() {
            if tabs.is_empty() {
                tabs.push(pane_id.clone());
            }
            tabs.extend(tabs_in(&gone));
        }
    }
    let mut hidden = hidden.iter();
    while cells.len() < preset.slots() {
        let behind = cells.iter_mut().find_map(|c| match c {
            LayoutNode::Pane { pane_id, tabs } => {
                let id = tabs.iter().find(|t| *t != pane_id)?.clone();
                let left = tabs.iter().filter(|t| **t != id).cloned().collect();
                *c = group(pane_id.clone(), left);
                Some(id)
            }
            _ => None,
        });
        cells.push(match behind.or_else(|| hidden.next().cloned()) {
            Some(id) => pane(&id),
            None => LayoutNode::Empty {
                slot_id: new_slot_id(),
            },
        });
    }
    match preset {
        Preset::One => cells.remove(0),
        Preset::Two | Preset::Three => split(SplitDir::Row, cells, &[]),
        Preset::Four | Preset::Six => {
            let bottom = cells.split_off(preset.slots() / 2);
            split(
                SplitDir::Col,
                vec![
                    split(SplitDir::Row, cells, &[]),
                    split(SplitDir::Row, bottom, &[]),
                ],
                &[],
            )
        }
    }
}

/// `detectPreset`: which preset the tree is exactly (shape and even sizes), if any.
pub fn detect_preset(node: Option<&LayoutNode>) -> Option<Preset> {
    let leaf = |n: &LayoutNode| !matches!(n, LayoutNode::Split { .. });
    let evenly = |sizes: &[f64]| {
        sizes
            .iter()
            .all(|s| (s - 100.0 / sizes.len() as f64).abs() < 0.5)
    };
    match node? {
        n if leaf(n) => Some(Preset::One),
        LayoutNode::Split {
            dir: SplitDir::Row,
            sizes,
            children,
        } if children.iter().all(leaf) && evenly(sizes) => match children.len() {
            2 => Some(Preset::Two),
            3 => Some(Preset::Three),
            _ => None,
        },
        LayoutNode::Split {
            dir: SplitDir::Col,
            sizes,
            children,
        } if children.len() == 2 && evenly(sizes) => [(Preset::Four, 2), (Preset::Six, 3)]
            .into_iter()
            .find(|(_, cols)| {
                children.iter().all(|r| {
                    matches!(r, LayoutNode::Split { dir: SplitDir::Row, sizes, children }
                        if children.len() == *cols && children.iter().all(leaf) && evenly(sizes))
                })
            })
            .map(|(p, _)| p),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_build_and_detect() {
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let mut n = 0;
        let mut slot = || {
            n += 1;
            format!("s{n}")
        };
        let build = |p, ids: &[String], slot: &mut dyn FnMut() -> String| {
            build_preset(p, auto_grid(ids).as_ref(), &[], slot)
        };
        let four = build(Preset::Four, &ids, &mut slot);
        assert_eq!(pane_ids(Some(&four)), ["a", "b", "c"]);
        assert_eq!(empty_slot_ids(Some(&four)), ["s1"]);
        assert_eq!(detect_preset(Some(&four)), Some(Preset::Four));
        let two = build(Preset::Two, &ids, &mut slot);
        assert_eq!(pane_ids(Some(&two)), ["a", "b"]);
        // The third is a tab of the last place, not gone.
        assert_eq!(tabs_with(Some(&two), "c").unwrap(), ["b", "c"]);
        // Three columns bring it forward again.
        let three = build_preset(Preset::Three, Some(&two), &[], &mut slot);
        assert_eq!(shape_key(&three), "row(p-a,p-b,p-c)");
        let hid = build_preset(Preset::Two, Some(&pane("a")), &["h".into()], &mut slot);
        assert_eq!(pane_ids(Some(&hid)), ["a", "h"]);
        assert_eq!(detect_preset(Some(&two)), Some(Preset::Two));
        assert_eq!(
            detect_preset(Some(&build(Preset::One, &ids, &mut slot))),
            Some(Preset::One)
        );
        assert_eq!(
            detect_preset(Some(&build(Preset::Three, &ids, &mut slot))),
            Some(Preset::Three)
        );
        let six = build(Preset::Six, &ids, &mut slot);
        assert_eq!(pane_ids(Some(&six)), ["a", "b", "c"]);
        assert_eq!(empty_slot_ids(Some(&six)).len(), 3);
        assert_eq!(
            shape_key(&six).matches("row(").count(),
            2,
            "two rows of three"
        );
        assert_eq!(detect_preset(Some(&six)), Some(Preset::Six));
        let uneven = split(SplitDir::Row, vec![pane("a"), pane("b")], &[70.0, 30.0]);
        assert_eq!(detect_preset(Some(&uneven)), None);
        assert_eq!(detect_preset(None), None);
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn grids() {
        assert_eq!(shape_key(&auto_grid(&ids(&["a"])).unwrap()), "p-a");
        assert_eq!(
            shape_key(&auto_grid(&ids(&["a", "b", "c"])).unwrap()),
            "row(p-a,p-b,p-c)"
        );
        assert_eq!(
            shape_key(&auto_grid(&ids(&["a", "b", "c", "d"])).unwrap()),
            "col(row(p-a,p-b),row(p-c,p-d))"
        );
        assert_eq!(
            shape_key(&auto_grid(&ids(&["a", "b", "c", "d", "e"])).unwrap()),
            "col(row(p-a,p-b,p-c),row(p-d,p-e))"
        );
        assert!(auto_grid(&[]).is_none());
    }

    #[test]
    fn prune_and_normalize() {
        let t = split(
            SplitDir::Row,
            vec![pane("a"), pane("b"), pane("a")],
            &[20.0, 30.0, 50.0],
        );
        let n = normalize_layout(Some(&t), &ids(&["a"])).unwrap();
        assert_eq!(n, pane("a"));
        let n = normalize_layout(Some(&t), &ids(&["a", "b"])).unwrap();
        let LayoutNode::Split { sizes, .. } = &n else {
            panic!()
        };
        assert_eq!(sizes, &vec![40.0, 60.0]);
        assert_eq!(remove_pane(Some(&pane("a")), "a"), None);
    }

    #[test]
    fn placing_panes() {
        let grid = auto_grid(&ids(&["a", "b", "c"])).unwrap();
        assert_eq!(
            shape_key(&place_new_pane(Some(&grid), "d", None, None, SplitDir::Row)),
            "col(row(p-a,p-b),row(p-c,p-d))"
        );
        let custom = split(SplitDir::Col, vec![pane("a"), pane("b")], &[70.0, 30.0]);
        let placed = place_new_pane(Some(&custom), "c", None, Some("a"), SplitDir::Col);
        assert_eq!(shape_key(&placed), "col(p-a,p-c,p-b)");
        let LayoutNode::Split { sizes, .. } = &placed else {
            panic!()
        };
        assert_eq!(sizes, &vec![35.0, 35.0, 30.0]);
        let slotted = split(
            SplitDir::Row,
            vec![
                pane("a"),
                LayoutNode::Empty {
                    slot_id: "s".into(),
                },
            ],
            &[],
        );
        assert_eq!(
            shape_key(&place_new_pane(
                Some(&slotted),
                "z",
                None,
                None,
                SplitDir::Row
            )),
            "row(p-a,p-z)"
        );
    }

    #[test]
    fn sizes_and_swap() {
        let t = split(
            SplitDir::Row,
            vec![
                pane("a"),
                split(SplitDir::Col, vec![pane("b"), pane("c")], &[]),
            ],
            &[],
        );
        let t2 = set_sizes_at(&t, &[1], &[1.0, 3.0]);
        let LayoutNode::Split { children, .. } = &t2 else {
            panic!()
        };
        let LayoutNode::Split { sizes, .. } = &children[1] else {
            panic!()
        };
        assert_eq!(sizes, &vec![25.0, 75.0]);
        assert_eq!(
            shape_key(&swap_panes(&t, "a", "c")),
            "row(p-c,col(p-b,p-a))"
        );
    }

    fn tabbed() -> LayoutNode {
        split(
            SplitDir::Row,
            vec![group("b".into(), ids(&["a", "b", "c"])), pane("d")],
            &[],
        )
    }

    fn tabs(n: &LayoutNode) -> Vec<String> {
        (groups(Some(n)).iter())
            .map(|g| {
                let LayoutNode::Pane { pane_id, .. } = g else {
                    unreachable!()
                };
                let t = tabs_in(g).into_iter();
                let t = t.map(|t| if t == *pane_id { format!("[{t}]") } else { t });
                t.collect::<Vec<_>>().join(" ")
            })
            .collect()
    }

    #[test]
    fn tabs_open_show_and_close() {
        let t = tabbed();
        assert_eq!(tabs(&t), ["a [b] c", "[d]"]);
        assert_eq!(pane_ids(Some(&t)), ["b", "d"]);
        assert_eq!(tab_ids(Some(&t)), ["a", "b", "c", "d"]);
        assert_eq!(tabs(&show_tab(&t, "c")), ["a b [c]", "[d]"]);
        // Closing the shown tab shows the next one, the last one's neighbour at the end.
        assert_eq!(tabs(&remove_pane(Some(&t), "b").unwrap()), ["a [c]", "[d]"]);
        let end = show_tab(&t, "c");
        assert_eq!(
            tabs(&remove_pane(Some(&end), "c").unwrap()),
            ["a [b]", "[d]"]
        );
        assert_eq!(tabs(&remove_pane(Some(&t), "a").unwrap()), ["[b] c", "[d]"]);
        assert_eq!(tabs(&remove_pane(Some(&t), "d").unwrap()), ["a [b] c"]);
        // Opened: beside the focused one's tabs; one that is open is shown.
        assert_eq!(
            tabs(&open_tab(Some(&t), "e", None, Some("d"))),
            ["a [b] c", "d [e]"]
        );
        assert_eq!(
            tabs(&open_tab(Some(&t), "e", None, None)),
            ["a b c [e]", "[d]"]
        );
        assert_eq!(
            tabs(&open_tab(Some(&t), "a", None, Some("d"))),
            ["[a] b c", "[d]"]
        );
        assert_eq!(tabs(&open_tab(None, "a", None, None)), ["[a]"]);
    }

    #[test]
    fn a_tab_goes_into_an_empty_slot() {
        let one = group("a".into(), vec!["a".into(), "b".into()]);
        let wide = split_empty(&one, "a", "s".into(), SplitDir::Row);
        assert_eq!(empty_slot_ids(Some(&wide)), ["s"]);
        let two = tab_to_slot(&wide, "b", "s");
        assert_eq!(pane_ids(Some(&two)), ["a", "b"]);
        assert!(empty_slot_ids(Some(&two)).is_empty());
        // A place's only tab leaves the slot it went to.
        let alone = split_empty(&pane("a"), "a", "s".into(), SplitDir::Row);
        assert_eq!(tab_to_slot(&alone, "a", "s"), pane("a"));
    }

    #[test]
    fn tabs_move_and_split() {
        let t = tabbed();
        assert_eq!(tabs(&move_tab(&t, "a", "c", Some(2))), ["b c [a]", "[d]"]);
        assert_eq!(tabs(&move_tab(&t, "c", "c", Some(0))), ["[c] a b", "[d]"]);
        assert_eq!(tabs(&move_tab(&t, "b", "d", None)), ["a [c]", "d [b]"]);
        // The last tab of a place takes the place with it.
        assert_eq!(tabs(&move_tab(&t, "d", "a", Some(1))), ["a [d] b c"]);
        assert_eq!(move_tab(&pane("a"), "a", "a", None), pane("a"));
        let right = split_tab(&t, "c", "c", SplitDir::Row, false);
        assert_eq!(tabs(&right), ["a [b]", "[c]", "[d]"]);
        let above = split_tab(&t, "a", "d", SplitDir::Col, true);
        assert_eq!(shape_key(&above), "row(p-b,col(p-a,p-d))");
        assert_eq!(split_tab(&t, "d", "d", SplitDir::Row, false), t);
        assert_eq!(tabs(&swap_panes(&t, "a", "d")), ["[d]", "a [b] c"]);
        assert_eq!(tabs(&swap_ids(&t, "b", "d")), ["a [d] c", "[b]"]);
        assert_eq!(tabs(&swap_ids(&t, "b", "c")), ["a c [b]", "[d]"]);
        // A regular grid stays one, with the tabs.
        let more = place_new_pane(Some(&t), "e", None, None, SplitDir::Row);
        assert_eq!(tabs(&more), ["a [b] c", "[d]", "[e]"]);
    }

    #[test]
    fn tabs_are_saved_beside_what_older_versions_read() {
        let v = serde_json::to_value(tabbed()).unwrap();
        assert_eq!(v["children"][0]["paneId"], "b");
        assert_eq!(v["children"][0]["tabs"], serde_json::json!(["a", "b", "c"]));
        assert_eq!(
            v["children"][1],
            serde_json::json!({"type": "pane", "paneId": "d"})
        );
        assert_eq!(crate::config::parse_layout(&v, "layout").unwrap(), tabbed());
        // Old files, and tabs that make no sense.
        let old = serde_json::json!({"type": "pane", "paneId": "a"});
        assert_eq!(crate::config::parse_layout(&old, "l").unwrap(), pane("a"));
        let odd = serde_json::json!({"type": "pane", "paneId": "a", "tabs": ["b", 3, "b", ""]});
        assert_eq!(
            tabs(&crate::config::parse_layout(&odd, "l").unwrap()),
            ["[a] b"]
        );
    }
}
