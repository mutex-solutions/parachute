//! Which nodes of a big snapshot the model gets to see.
//!
//! A web page can have well over a thousand nodes, far more than a view's
//! line budget. Showing the first N in document order loses whatever the page
//! puts late: on eBay that is the product list, and in Chromium even the
//! address bar, which comes after the page. So nodes are picked by priority:
//!
//! 0. the focused node, text inputs, dialogs and alerts, and the browser's own
//!    controls (everything outside the web `document`);
//! 1. what is on screen;
//! 2. off-screen controls and headings;
//! 3. off-screen text;
//! 4. the tail of long runs of plain links (footers, filter lists, related
//!    searches) and the third and later copies of a repeated label.
//!
//! Lines that only repeat their parent's name (the `text` inside a link, the
//! `image` inside an image link) are never shown: they cost a line and say
//! nothing new. They stay in the snapshot, so queries still match them.
//!
//! The ideas follow browser-use's DOM serializer (interactive and in-view
//! first, hints about what is hidden) and computer-use-linux's
//! interactive-first tree encoding; the code is Parachute's own.
use crate::{Node, Ui};
use std::collections::HashMap;

/// Roles a user acts on. A link is a control too.
const CONTROLS: &[&str] = &[
    "button",
    "toggle",
    "checkbox",
    "radio",
    "menuitem",
    "menu",
    "input",
    "combobox",
    "spinbutton",
    "slider",
    "switch",
    "tab",
    "link",
    "item",
];

/// Roles always worth a line when a page is too big: they say where you are.
const SIGNPOSTS: &[&str] = &["heading", "landmark", "dialog", "alert"];

/// Roles that only carry a label, and may repeat their parent's.
const LABELS: &[&str] = &["text", "image", "label", "static"];

/// Runs of plain links longer than this keep only their first `RUN_KEEP`.
const RUN_MIN: usize = 7;
const RUN_KEEP: usize = 4;

/// How many copies of the same role and name get normal priority.
const REPEAT_KEEP: usize = 2;

/// The lowest priority; also used for demoted nodes.
const LAST: u8 = 4;

/// Characters of view one `limit` line is worth: the old line-count limit
/// times this is the character budget, about what the old views cost.
pub const CHARS_PER_LINE: usize = 30;

/// The result of picking: which nodes to print, and which to drop silently.
pub struct Picked {
    /// Per node: print it.
    pub shown: Vec<bool>,
    /// Per node: never print it, and do not count it as hidden: it repeats
    /// its parent's name, or is an unnamed wrapper around one shown node.
    pub silent: Vec<bool>,
}

/// Index of each node's parent (the nearest earlier node with a smaller depth).
pub fn parents(nodes: &[Node]) -> Vec<Option<usize>> {
    let mut stack: Vec<usize> = Vec::new();
    nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            while stack.last().is_some_and(|&p| nodes[p].depth >= n.depth) {
                stack.pop();
            }
            let parent = stack.last().copied();
            stack.push(i);
            parent
        })
        .collect()
}

/// A label node whose name is already part of its parent's name, with no
/// value or children of its own.
fn is_echo(nodes: &[Node], parents: &[Option<usize>], i: usize) -> bool {
    let n = &nodes[i];
    let Some(p) = parents[i] else { return false };
    let name = n.name.trim();
    let leaf = nodes.get(i + 1).is_none_or(|next| next.depth <= n.depth);
    leaf && LABELS.contains(&n.role.as_str())
        && !name.is_empty()
        && (n.value.is_empty() || n.value == n.name)
        && says(&nodes[p].name, name)
}

/// Does `parent` contain `label` as whole words? "Off" in "Offline maps" is not, and a switch
/// position or a number is news even where the parent has the same word.
fn says(parent: &str, label: &str) -> bool {
    if parent.trim() == label {
        return true;
    }
    let is_news = ["on", "off", "yes", "no"]
        .iter()
        .any(|w| label.eq_ignore_ascii_case(w))
        || !label.chars().any(char::is_alphabetic);
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    !is_news
        && parent.match_indices(label).any(|(at, _)| {
            edge(parent[..at].chars().next_back()) && edge(parent[at + label.len()..].chars().next())
        })
}

/// Pick nodes for a view of about `limit` lines: `cost(node)` is the length
/// of its line, and the budget is `limit * CHARS_PER_LINE` characters. A tree
/// of at most `limit` nodes (not counting echoes), or one within the budget,
/// is shown whole, in order, as before.
pub fn pick(ui: &Ui, limit: usize, cost: impl Fn(&Node) -> usize) -> Picked {
    let nodes = &ui.nodes;
    let parents = parents(nodes);
    let echo: Vec<bool> = (0..nodes.len()).map(|i| is_echo(nodes, &parents, i)).collect();
    let costs: Vec<usize> = nodes.iter().map(&cost).collect();
    let visible = echo.iter().filter(|e| !**e).count();
    let total: usize = (0..nodes.len()).filter(|&i| !echo[i]).map(|i| costs[i]).sum();
    let budget = limit.saturating_mul(CHARS_PER_LINE);
    if visible <= limit || total <= budget {
        return Picked {
            shown: echo.iter().map(|e| !e).collect(),
            silent: echo,
        };
    }
    let rank = priorities(ui, &parents, &echo);
    let mut shown = vec![false; nodes.len()];
    let mut used = 0usize;
    'tiers: for tier in 0..=LAST {
        for i in 0..nodes.len() {
            if echo[i] || shown[i] || rank[i] != tier {
                continue;
            }
            // A node brings its unshown ancestors along, so the tree stays readable.
            let mut chain = vec![i];
            let mut up = parents[i];
            while let Some(p) = up {
                if shown[p] {
                    break;
                }
                chain.push(p);
                up = parents[p];
            }
            let add: usize = chain.iter().map(|&c| costs[c]).sum();
            if used + add > budget {
                // Nearly full: stop looking; otherwise a shorter line may still fit.
                if used + MIN_LINE > budget {
                    break 'tiers;
                }
                continue;
            }
            used += add;
            for c in chain {
                shown[c] = true;
            }
        }
    }
    let mut silent = echo;
    for (i, wrapper) in wrappers(ui, &parents, &shown).into_iter().enumerate() {
        if wrapper {
            shown[i] = false;
            silent[i] = true;
        }
    }
    Picked { shown, silent }
}

/// The shortest line worth trying to fit.
const MIN_LINE: usize = 12;

/// Per node: shown, but an unnamed, stateless wrapper with exactly one shown
/// child, so its line says nothing (`item` around a `link`).
fn wrappers(ui: &Ui, parents: &[Option<usize>], shown: &[bool]) -> Vec<bool> {
    let mut kids = vec![0usize; shown.len()];
    for (i, p) in parents.iter().enumerate() {
        if let Some(p) = p
            && shown[i]
        {
            kids[*p] += 1;
        }
    }
    ui.nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            shown[i]
                && kids[i] == 1
                && n.name.is_empty()
                && n.value.is_empty()
                && ui.focus != Some(n.id)
                && matches!(
                    n.role.as_str(),
                    "item" | "list" | "group" | "grouping" | "section" | "g"
                )
                && !n
                    .states
                    .iter()
                    .any(|s| matches!(s.as_str(), "focused" | "selected" | "checked" | "expanded"))
        })
        .collect()
}

/// Priority per node, 0 (always) to `LAST` (only if there is room).
fn priorities(ui: &Ui, parents: &[Option<usize>], echo: &[bool]) -> Vec<u8> {
    let nodes = &ui.nodes;
    let has_document = nodes.iter().any(|n| n.role == "document");
    let mut in_document = vec![false; nodes.len()];
    for i in 0..nodes.len() {
        in_document[i] = nodes[i].role == "document" || parents[i].is_some_and(|p| in_document[p]);
    }
    let plain_link = plain_links(nodes, parents, echo);
    let demoted_runs = long_run_tails(parents, &plain_link, echo);
    let mut seen: HashMap<(&str, &str), usize> = HashMap::new();
    nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let s = |x: &str| n.states.contains(x);
            let base = if ui.focus == Some(n.id)
                || s("focused")
                || s("editable")
                || matches!(
                    n.role.as_str(),
                    "input" | "combobox" | "dialog" | "alert" | "document"
                )
                || (has_document && !in_document[i])
            {
                0
            } else if !s("offscreen") {
                1
            } else if CONTROLS.contains(&n.role.as_str()) || SIGNPOSTS.contains(&n.role.as_str()) {
                2
            } else {
                3
            };
            if base == 0 {
                return 0;
            }
            let copies = seen.entry((n.role.as_str(), n.name.as_str())).or_default();
            *copies += 1;
            let repeated = !n.name.is_empty() && *copies > REPEAT_KEEP;
            if demoted_runs[i] || repeated { LAST } else { base }
        })
        .collect()
}

/// Per node: a "plain link" unit, i.e. a link with nothing but echoes under
/// it, or an unnamed container holding exactly one such link and nothing else.
fn plain_links(nodes: &[Node], parents: &[Option<usize>], echo: &[bool]) -> Vec<bool> {
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for (i, p) in parents.iter().enumerate() {
        if let Some(p) = p
            && !echo[i]
        {
            children[*p].push(i);
        }
    }
    let mut plain = vec![false; nodes.len()];
    // Children come after their parent, so walk backwards.
    for i in (0..nodes.len()).rev() {
        let n = &nodes[i];
        plain[i] = if n.role == "link" {
            children[i].is_empty()
        } else {
            n.name.is_empty() && children[i].len() == 1 && plain[children[i][0]]
        };
    }
    plain
}

/// Per node: inside a long run of plain-link siblings, past the first few.
/// Every node under a demoted sibling is demoted with it.
fn long_run_tails(parents: &[Option<usize>], plain: &[bool], echo: &[bool]) -> Vec<bool> {
    let n = parents.len();
    let mut by_parent: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for i in 0..n {
        if !echo[i] {
            by_parent.entry(parents[i]).or_default().push(i);
        }
    }
    let mut tail = vec![false; n];
    for siblings in by_parent.values() {
        let mut run: Vec<usize> = Vec::new();
        let mut flush = |run: &mut Vec<usize>| {
            if run.len() >= RUN_MIN {
                for &i in &run[RUN_KEEP..] {
                    tail[i] = true;
                }
            }
            run.clear();
        };
        for &i in siblings {
            if plain[i] {
                run.push(i);
            } else {
                flush(&mut run);
            }
        }
        flush(&mut run);
    }
    // Spread to descendants (they follow their ancestor in order).
    for i in 0..n {
        if let Some(p) = parents[i]
            && tail[p]
        {
            tail[i] = true;
        }
    }
    tail
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u64, depth: u16, role: &str, name: &str) -> Node {
        let mut n = Node::new(id, role, name);
        n.depth = depth;
        n
    }

    #[test]
    fn parents_follow_depth() {
        let nodes = vec![
            node(1, 0, "list", ""),
            node(2, 1, "link", "a"),
            node(3, 2, "text", "a"),
            node(4, 1, "link", "b"),
        ];
        assert_eq!(parents(&nodes), vec![None, Some(0), Some(1), Some(0)]);
    }

    #[test]
    fn text_repeating_its_link_is_an_echo() {
        let nodes = vec![
            node(1, 0, "link", "mechanical keyboard 60"),
            node(2, 1, "text", "keyboard"),
            node(3, 1, "text", "other"),
        ];
        let p = parents(&nodes);
        assert!(is_echo(&nodes, &p, 1));
        assert!(!is_echo(&nodes, &p, 2));
        assert!(!is_echo(&nodes, &p, 0));
    }

    #[test]
    fn small_views_show_everything_but_echoes() {
        let ui = Ui {
            nodes: vec![
                node(1, 0, "link", "Deals"),
                node(2, 1, "text", "Deals"),
                node(3, 0, "button", "Go"),
            ],
            ..Ui::default()
        };
        assert_eq!(pick(&ui, 10, |_| 10).shown, vec![true, false, true]);
    }

    #[test]
    fn long_link_runs_keep_their_head() {
        let mut nodes = vec![node(1, 0, "list", "")];
        for k in 0..10 {
            nodes.push(node(10 + k, 1, "item", ""));
            nodes.push(node(100 + k, 2, "link", &format!("filter {k}")));
        }
        let p = parents(&nodes);
        let echo = vec![false; nodes.len()];
        let plain = plain_links(&nodes, &p, &echo);
        assert!(plain[1] && plain[2]);
        let tail = long_run_tails(&p, &plain, &echo);
        let demoted_links = (0..nodes.len())
            .filter(|&i| tail[i] && nodes[i].role == "link")
            .count();
        assert_eq!(demoted_links, 10 - RUN_KEEP);
        assert!(!tail[2], "the first link stays");
    }

    #[test]
    fn browser_chrome_and_on_screen_content_beat_offscreen_lists() {
        // window: a document with 30 offscreen footer links, then the address bar.
        let mut nodes = vec![node(1, 0, "button", "Back"), node(2, 0, "document", "Shop")];
        nodes.push(node(3, 1, "heading", "Results"));
        let mut product = node(4, 1, "link", "First product");
        product.states.insert("offscreen".into());
        nodes.push(product);
        for k in 0..30 {
            let mut l = node(10 + k, 1, "link", &format!("footer {k}"));
            l.states.insert("offscreen".into());
            nodes.push(l);
        }
        let mut bar = node(99, 0, "input", "Address and search bar");
        bar.states.insert("editable".into());
        nodes.push(bar);
        let ui = Ui {
            nodes,
            ..Ui::default()
        };
        let picked = pick(&ui, 10, |_| CHARS_PER_LINE);
        let shown: Vec<&str> = ui
            .nodes
            .iter()
            .zip(&picked.shown)
            .filter(|(_, s)| **s)
            .map(|(n, _)| n.name.as_str())
            .collect();
        assert!(shown.contains(&"Address and search bar"));
        assert!(shown.contains(&"Back"));
        assert!(shown.contains(&"First product"));
        assert!(shown.contains(&"Results"));
        assert!(shown.len() <= 10);
        assert!(!shown.contains(&"footer 29"));
    }
}

#[cfg(test)]
mod wrapper_tests {
    use super::*;

    #[test]
    fn an_item_around_one_link_is_not_printed_when_cutting() {
        let mut nodes = Vec::new();
        for k in 0..40 {
            let mut item = Node::new(k * 2, "item", "");
            item.depth = 0;
            let mut link = Node::new(k * 2 + 1, "link", &format!("product {k}"));
            link.depth = 1;
            nodes.push(item);
            nodes.push(link);
        }
        let ui = Ui {
            nodes,
            ..Ui::default()
        };
        let picked = pick(&ui, 10, |_| CHARS_PER_LINE);
        assert!(picked.shown[1], "the first link is shown");
        assert!(!picked.shown[0] && picked.silent[0], "its item is folded away");
    }
}
