//! Turns the app's `observe` result (every node of every window, flat and
//! depth-first) into the core's `Ui`: what the model reads and the runtime queries.
use parachute_core::{Node, Ui};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

/// What the platform keeps per shown node, to act on it later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handle {
    /// The node's index in the phone's read (`id` in the method arguments).
    pub index: u64,
    pub editable: bool,
    pub scrollable: bool,
    pub area: i64,
}

#[derive(Debug, Default)]
pub struct Screen {
    pub ui: Ui,
    pub generation: u64,
    pub handles: HashMap<u64, Handle>,
    pub keyboard: bool,
}

/// Node ids that stay the same from read to read while a node stays the same node:
/// the runtime's `stable_ms` needs that. A node is "the same" when it sits at the same
/// place in the same window with the same class, view id and label (an input's text
/// may change). A node that leaves the screen and returns gets a new id; ids are never
/// handed to a different node.
#[derive(Debug, Default)]
pub struct Ids {
    known: HashMap<String, u64>,
    next: u64,
}

impl Ids {
    fn sweep(&mut self, keys: Vec<String>) -> Vec<u64> {
        let mut now = HashMap::with_capacity(keys.len());
        let ids = keys
            .into_iter()
            .map(|k| {
                // Two nodes of one read never share an id, whatever their keys.
                let id = match self.known.get(&k) {
                    Some(id) if !now.values().any(|v| v == id) => *id,
                    _ => {
                        self.next += 1;
                        self.next
                    }
                };
                now.insert(k, id);
                id
            })
            .collect();
        self.known = now;
        ids
    }
}

struct Raw<'a> {
    index: u64,
    window: i64,
    path: &'a str,
    depth: usize,
    class: &'a str,
    text: &'a str,
    desc: &'a str,
    hint: &'a str,
    view_id: &'a str,
    flags: BTreeSet<&'a str>,
    area: i64,
}

impl Raw<'_> {
    fn has(&self, flag: &str) -> bool {
        self.flags.contains(flag)
    }
    fn label(&self) -> &str {
        if !self.text.is_empty() {
            self.text
        } else {
            self.desc
        }
    }
    fn checkable(&self) -> bool {
        self.has("checkable") || matches!(role_of_class(self.class), Some("switch" | "checkbox" | "radio"))
    }
}

fn role_of_class(class: &str) -> Option<&'static str> {
    let short = class.rsplit('.').next().unwrap_or(class);
    let short = short.rsplit('$').next().unwrap_or(short);
    Some(match short {
        "Button" | "ImageButton" | "MaterialButton" | "AppCompatButton" | "FloatingActionButton" | "Chip" => {
            "button"
        }
        "EditText"
        | "AutoCompleteTextView"
        | "MultiAutoCompleteTextView"
        | "TextInputEditText"
        | "AppCompatEditText" => "input",
        "Switch" | "SwitchCompat" | "SwitchMaterial" | "MaterialSwitch" | "ToggleButton" => "switch",
        "CheckBox" | "AppCompatCheckBox" | "CheckedTextView" => "checkbox",
        "RadioButton" | "AppCompatRadioButton" => "radio",
        "ImageView" | "AppCompatImageView" | "Image" => "image",
        "SeekBar" | "Slider" => "slider",
        "ProgressBar" => "progress",
        "Spinner" | "AppCompatSpinner" => "combobox",
        "RecyclerView"
        | "ListView"
        | "GridView"
        | "ScrollView"
        | "HorizontalScrollView"
        | "NestedScrollView"
        | "ViewPager"
        | "ViewPager2" => "list",
        "Tab" | "TabView" => "tab",
        "WebView" => "web",
        _ => return None,
    })
}

fn role(n: &Raw, in_web: bool, in_clickable: bool) -> &'static str {
    if n.has("editable") {
        return "input";
    }
    if let Some(r) = role_of_class(n.class) {
        // A picture you can press with a label is a button to the user.
        if r == "image" && n.has("clickable") && !n.label().is_empty() {
            return "button";
        }
        return r;
    }
    if n.has("checkable") {
        "checkbox"
    } else if n.has("range") {
        "slider"
    } else if n.has("scrollable") {
        "list"
    } else if n.has("clickable") {
        // Web pages mark links only as pressable text; the class says nothing.
        if in_web && !n.label().is_empty() {
            "link"
        } else {
            "button"
        }
    } else if n.has("heading") {
        "heading"
    } else if in_clickable && n.text.is_empty() && !n.desc.is_empty() {
        // Compose puts the press on a wrapper and the label on the icon inside it.
        if in_web { "link" } else { "button" }
    } else {
        "text"
    }
}

/// `com.app:id/search_button` -> `search_button`.
fn id_tail(view_id: &str) -> &str {
    view_id.rsplit('/').next().unwrap_or(view_id)
}

/// `apps` are (package, label) pairs, for the window title.
pub fn build(raw: &Value, apps: &[(String, String)], ids: &mut Ids) -> Screen {
    let generation = raw["gen"].as_u64().unwrap_or(0);
    let package = raw["app"].as_str().map(str::to_string);
    let empty = Vec::new();
    let all: Vec<Raw> = raw["nodes"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .map(|n| {
            let flags: BTreeSet<&str> = n["flags"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut text = n["text"].as_str().unwrap_or("").trim();
            let mut desc = n["desc"].as_str().unwrap_or("").trim();
            // What is typed in a password field stops here, before anything can use it as a name,
            // a value or a row's title. The app drops it too; an older app does not.
            if flags.contains("password") {
                if desc == text {
                    desc = "";
                }
                text = "";
            }
            let b: Vec<i64> = n["bounds"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            let area = if b.len() == 4 {
                (b[2] - b[0]).max(0) * (b[3] - b[1]).max(0)
            } else {
                0
            };
            Raw {
                index: n["id"].as_u64().unwrap_or(0),
                window: n["window"].as_i64().unwrap_or(0),
                path: n["path"].as_str().unwrap_or(""),
                depth: n["depth"].as_u64().unwrap_or(0) as usize,
                class: n["class"].as_str().unwrap_or(""),
                text,
                desc,
                hint: n["hint"].as_str().unwrap_or("").trim(),
                view_id: n["view_id"].as_str().unwrap_or(""),
                flags,
                area,
            }
        })
        .collect();

    // The status and navigation bars are noise unless a system window is what the user
    // is looking at (the notification shade) or there is nothing else.
    let has_app_nodes = all.iter().any(|n| !n.has("system"));
    let show_system = raw["active_is_system"].as_bool().unwrap_or(false) || !has_app_nodes;
    let visible = |n: &Raw| !n.has("hidden") && (show_system || !n.has("system"));

    // parent[i] = index into `all` of the node's parent, from the depth-first order.
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(all.len());
    let mut in_web: Vec<bool> = Vec::with_capacity(all.len());
    let mut stack: Vec<usize> = Vec::new();
    for (i, n) in all.iter().enumerate() {
        while stack.last().is_some_and(|&p| all[p].depth >= n.depth) {
            stack.pop();
        }
        parent.push(stack.last().copied());
        in_web.push(n.class.ends_with("WebView") || stack.last().is_some_and(|&p| in_web[p]));
        stack.push(i);
    }
    // Per node: labelled nodes and checkable nodes in its subtree (itself excluded for labels).
    let mut labelled_below = vec![0u32; all.len()];
    let mut checkables = vec![0u32; all.len()];
    for i in (0..all.len()).rev() {
        let n = &all[i];
        if !visible(n) {
            continue;
        }
        if n.checkable() {
            checkables[i] += 1;
        }
        if let Some(p) = parent[i] {
            labelled_below[p] +=
                labelled_below[i] + u32::from(!n.label().is_empty() || n.has("editable") || n.checkable());
            checkables[p] += checkables[i];
        }
    }
    // A switch usually has no text of its own; its row's title names it.
    let row_title = |i: usize| -> Option<&str> {
        let mut up = parent[i];
        for _ in 0..3 {
            let p = up?;
            if checkables[p] != 1 {
                return None;
            }
            let end = (p + 1..all.len())
                .find(|&j| all[j].depth <= all[p].depth)
                .unwrap_or(all.len());
            if let Some(t) = (p + 1..end)
                .map(|j| &all[j])
                .find(|n| visible(n) && !n.text.is_empty() && !n.checkable())
            {
                return Some(t.text);
            }
            if !all[p].desc.is_empty() {
                return Some(all[p].desc);
            }
            up = parent[p];
        }
        None
    };

    let mut nodes = Vec::new();
    let mut kept: Vec<(String, Handle, bool)> = Vec::new();
    let mut shown_depth: Vec<Option<u16>> = vec![None; all.len()];
    for (i, n) in all.iter().enumerate() {
        let above = parent[i].and_then(|p| shown_depth[p]);
        // Children of a dropped node hang from its nearest shown ancestor.
        shown_depth[i] = above;
        if !visible(n) {
            continue;
        }
        let in_clickable = parent[i]
            .is_some_and(|p| all[p].has("clickable") || parent[p].is_some_and(|g| all[g].has("clickable")));
        let role = role(n, in_web[i], in_clickable);
        let editable = n.has("editable");
        let (mut name, value) = if editable || n.has("password") {
            let label = if !n.hint.is_empty() {
                n.hint
            } else if !n.desc.is_empty() {
                n.desc
            } else {
                id_tail(n.view_id)
            };
            (label.to_string(), n.text.to_string())
        } else {
            (n.label().to_string(), String::new())
        };
        if name.is_empty() && n.checkable() {
            name = row_title(i).unwrap_or("").to_string();
        }
        let actionable = editable || n.checkable() || n.has("range");
        let keep = if !name.is_empty() || actionable {
            true
        } else if n.has("scrollable") {
            labelled_below[i] > 0
        } else if n.has("clickable") {
            // An icon with no label still needs a way to be pressed; a row with text inside
            // is pressed through that text.
            if labelled_below[i] == 0 && !n.view_id.is_empty() {
                name = id_tail(n.view_id).to_string();
                true
            } else {
                false
            }
        } else {
            false
        };
        if !keep {
            continue;
        }
        let mut node = Node::new(0, role, &name);
        node.value = value;
        if n.has("disabled") {
            node.states.remove("enabled");
        }
        for s in [
            "focused",
            "checked",
            "editable",
            "selected",
            "scrollable",
            "password",
        ] {
            if n.has(s) {
                node.states.insert(s.into());
            }
        }
        node.depth = above.map_or(0, |d| d + 1);
        shown_depth[i] = Some(node.depth);
        let key = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}\u{1}{}",
            n.window,
            n.path,
            n.class,
            n.view_id,
            if editable { "" } else { n.label() }
        );
        kept.push((
            key,
            Handle {
                index: n.index,
                editable,
                scrollable: n.has("scrollable"),
                area: n.area,
            },
            n.has("focused"),
        ));
        nodes.push(node);
    }
    let mut handles = HashMap::new();
    let mut focus = None;
    let assigned = ids.sweep(kept.iter().map(|k| k.0.clone()).collect());
    for ((node, (_, handle, focused)), id) in nodes.iter_mut().zip(kept).zip(assigned) {
        node.id = id;
        if focused && (focus.is_none() || handle.editable) {
            focus = Some(id);
        }
        handles.insert(id, handle);
    }

    let own = raw["own_app_in_front"].as_bool().unwrap_or(false);
    let app = package.or_else(|| own.then(|| "dev.parachute.android".to_string()));
    let window = app.as_ref().map(|p| {
        apps.iter()
            .find(|(pkg, _)| pkg == p)
            .map_or_else(|| p.clone(), |(_, label)| label.clone())
    });
    Screen {
        ui: Ui {
            window,
            app,
            focus,
            nodes,
            ..Ui::default()
        },
        generation,
        handles,
        keyboard: raw["keyboard"].as_bool().unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parachute_core::view;
    use serde_json::json;

    fn n(id: u64, depth: u64, class: &str, text: &str, desc: &str, flags: &[&str]) -> Value {
        json!({"id": id, "depth": depth, "window": 1, "path": id.to_string(), "class": class, "text": text, "desc": desc, "bounds": [0, 0, 100, 50], "flags": flags})
    }

    #[test]
    fn maps_roles_states_and_names_switch_rows() {
        let raw = json!({"gen": 3, "app": "com.android.settings", "keyboard": false, "nodes": [
            n(0, 0, "android.widget.FrameLayout", "", "", &[]),
            n(1, 1, "androidx.recyclerview.widget.RecyclerView", "", "", &["scrollable", "more_after"]),
            n(2, 2, "android.widget.LinearLayout", "", "", &["clickable"]),
            n(3, 3, "android.widget.TextView", "Dark theme", "", &[]),
            n(4, 3, "android.widget.Switch", "", "", &["checkable", "checked", "clickable"]),
            n(5, 2, "android.widget.ImageButton", "", "Search settings", &["clickable"]),
            n(10, 2, "android.view.View", "", "", &["clickable"]),
            n(11, 3, "android.view.View", "", "Send SMS", &[]),
            {"id": 6, "depth": 2, "window": 1, "class": "android.widget.EditText", "text": "abc", "hint": "Search", "view_id": "com.android.settings:id/query", "bounds": [0, 0, 10, 10], "flags": ["editable", "focused", "clickable"]},
            n(7, 0, "android.widget.FrameLayout", "", "", &["system"]),
            n(8, 1, "android.widget.TextView", "12:00", "", &["system"]),
            n(9, 2, "android.widget.Button", "Gone", "", &["hidden", "clickable"]),
        ]});
        let mut ids = Ids::default();
        let s = build(
            &raw,
            &[("com.android.settings".into(), "Settings".into())],
            &mut ids,
        );
        let text = view::render(&s.ui, 100);
        assert_eq!(
            text,
            "window \"Settings\" app \"com.android.settings\"\n  list [scrollable]\n    text \"Dark theme\"\n    switch \"Dark theme\" [checked]\n    button \"Search settings\"\n    button \"Send SMS\"\n    input \"Search\" value=\"abc\" [focused,editable]\n"
        );
        let id = |role: &str| s.ui.nodes.iter().find(|n| n.role == role).unwrap().id;
        assert_eq!(s.ui.focus, Some(id("input")));
        assert_eq!(s.handles[&id("switch")].index, 4);
        assert!(s.handles[&id("input")].editable);
        // The same screen read again keeps its ids; a changed label is a new node.
        let again = build(&raw, &[], &mut ids);
        assert_eq!(
            again.ui.nodes.iter().map(|n| n.id).collect::<Vec<_>>(),
            s.ui.nodes.iter().map(|n| n.id).collect::<Vec<_>>()
        );
        let mut changed = raw.clone();
        changed["nodes"][5]["desc"] = json!("Close");
        let third = build(&changed, &[], &mut ids);
        assert!(
            !s.ui
                .nodes
                .iter()
                .any(|n| n.id == third.ui.nodes.iter().find(|n| n.name == "Close").unwrap().id)
        );
        assert_eq!(
            third.ui.nodes.iter().find(|n| n.role == "switch").unwrap().id,
            id("switch")
        );
    }

    #[test]
    fn shows_system_windows_only_when_they_are_in_front() {
        let raw = json!({"gen": 1, "app": "com.android.systemui", "active_is_system": true, "nodes": [
            n(0, 0, "android.widget.FrameLayout", "", "", &["system"]),
            n(1, 1, "android.widget.TextView", "No notifications", "", &["system"]),
        ]});
        let s = build(&raw, &[], &mut Ids::default());
        assert_eq!(s.ui.nodes.len(), 1);
        assert_eq!(s.ui.window.as_deref(), Some("com.android.systemui"));
    }

    #[test]
    fn unlabelled_icon_gets_its_view_id_and_passwords_stay_private() {
        let raw = json!({"gen": 1, "app": "a.b", "nodes": [
            {"id": 0, "depth": 0, "class": "android.widget.ImageView", "view_id": "a.b:id/menu", "bounds": [0, 0, 5, 5], "flags": ["clickable"]},
            {"id": 1, "depth": 0, "class": "android.widget.EditText", "text": "••••", "hint": "Password", "bounds": [0, 0, 5, 5], "flags": ["editable", "password"]},
        ]});
        let s = build(&raw, &[], &mut Ids::default());
        assert_eq!(s.ui.nodes[0].name, "menu");
        assert_eq!(s.ui.nodes[0].role, "image");
        assert_eq!(s.ui.nodes[1].value, "");
        assert!(s.ui.nodes[1].states.contains("password"));
    }

    #[test]
    fn password_text_never_names_a_node() {
        let secret = "hunter2-marker";
        let raw = json!({"gen": 1, "app": "a.b", "nodes": [
            // A row: the password field and an unnamed "show it" checkbox that takes the row's title.
            n(0, 0, "android.widget.LinearLayout", "", "", &[]),
            n(1, 1, "android.widget.EditText", secret, "", &["editable", "password"]),
            n(2, 1, "android.widget.CheckBox", "", "", &["checkable", "clickable"]),
            // Password text that cannot be edited: with nothing else to call it, with a hint, and
            // with the same text again as its description.
            n(3, 0, "android.widget.TextView", secret, "", &["password"]),
            {"id": 4, "depth": 0, "class": "android.widget.TextView", "text": secret, "hint": "Wi-Fi password", "view_id": "a.b:id/key", "bounds": [0, 0, 5, 5], "flags": ["password"]},
            n(5, 0, "android.view.View", secret, secret, &["password", "clickable"]),
            // A checkable password node and a pressable one name themselves by their own text.
            n(6, 0, "android.widget.CheckedTextView", secret, "", &["password", "checkable"]),
            // A row whose title is still a real one.
            n(7, 0, "android.widget.LinearLayout", "", "", &[]),
            n(8, 1, "android.widget.EditText", secret, "", &["editable", "password"]),
            n(9, 1, "android.widget.TextView", "Show password", "", &[]),
            n(10, 1, "android.widget.Switch", "", "", &["checkable"]),
        ]});
        let s = build(&raw, &[], &mut Ids::default());
        let text = view::render(&s.ui, 100);
        assert!(!text.contains(secret), "{text}");
        assert!(!format!("{:?}", s.ui).contains(secret));
        assert!(text.contains("text \"Wi-Fi password\""), "{text}");
        assert!(text.contains("switch \"Show password\""), "{text}");
    }
}
