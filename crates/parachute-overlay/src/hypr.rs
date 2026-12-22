//! Hyprland glue through `hyprctl`: layer rules for our surfaces, the Escape
//! binding while Parachute is in charge, and a few options. Works with both
//! config languages (Lua on Omarchy 4, hyprlang elsewhere). Off Hyprland every
//! call is a quiet no-op.
use std::process::{Command, Stdio};

pub const PILL: &str = "parachute-pill";
pub const AURA: &str = "parachute-aura";
pub const MARK: &str = "parachute-marks";

fn hyprctl(args: &[&str]) -> Option<String> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let out = Command::new("hyprctl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn ok(reply: Option<String>) -> bool {
    reply.is_some_and(|r| {
        !r.to_lowercase().contains("error") && !r.contains("unknown") && !r.contains("invalid")
    })
}

/// Run a Lua statement (Hyprland with a Lua config).
fn eval(lua: &str) -> bool {
    ok(hyprctl(&["eval", lua]))
}

/// The Lua statements for our layer rules.
pub fn layer_rules_lua() -> [String; 2] {
    [
        format!(
            "hl.layer_rule({{ match = {{ namespace = \"^{PILL}$\" }}, blur = true, ignore_alpha = 0.3 }})"
        ),
        format!(
            "hl.layer_rule({{ match = {{ namespace = \"^({PILL}|{AURA}|{MARK})$\" }}, no_anim = true, animation = \"none\" }})"
        ),
    ]
}

/// Ask Hyprland to blur behind the pill and to leave our surfaces' animation to us.
/// Returns true when blur is on.
pub fn install_layer_rules() -> bool {
    let blur_on = hyprctl(&["getoption", "decoration:blur:enabled"])
        .is_none_or(|o| !o.contains("int: 0") && !o.contains("bool: false"));
    let lua = layer_rules_lua();
    if eval(&lua[0]) {
        eval(&lua[1]);
        return blur_on;
    }
    // hyprlang syntax.
    let a = ok(hyprctl(&[
        "keyword",
        "layerrule",
        &format!("blur on, match:namespace ^{PILL}$"),
    ])) || ok(hyprctl(&["keyword", "layerrule", &format!("blur, {PILL}")]));
    if a {
        let _ = hyprctl(&["keyword", "layerrule", &format!("ignorealpha 0.3, {PILL}")]);
        for ns in [PILL, AURA, MARK] {
            let _ = hyprctl(&["keyword", "layerrule", &format!("noanim, {ns}")]);
        }
    }
    a && blur_on
}

/// True when the desktop's animations are switched off (reduce motion).
pub fn animations_off() -> bool {
    hyprctl(&["getoption", "animations:enabled"])
        .is_some_and(|o| o.contains("int: 0") || o.contains("bool: false"))
}

fn stop_command() -> String {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(str::to_string));
    format!("{} stop --key", exe.unwrap_or_else(|| "parachute".into()))
}

/// The Lua global that holds our Escape binding, so that only ours is ever removed.
const ESC_HANDLE: &str = "PARACHUTE_ESC_BIND";

/// Does `binds` (the text of `hyprctl binds`) hold a plain Escape binding (no modifier)?
fn has_plain_escape(binds: &str) -> bool {
    binds.split("\n\n").any(|b| {
        let field = |name: &str| {
            b.lines()
                .find_map(|l| l.trim().strip_prefix(name))
                .map(|v| v.trim().to_ascii_lowercase())
        };
        field("key:").as_deref() == Some("escape") && field("modmask:").as_deref() == Some("0")
    })
}

/// Give Escape to Parachute: it runs `parachute stop --key`. Only called while work is going on.
/// The user's own Escape bindings stay as they are: ours is added beside them and kept by handle.
pub fn bind_escape() -> bool {
    let cmd = stop_command();
    if eval(&format!(
        "if not {ESC_HANDLE} then {ESC_HANDLE} = hl.bind(\"ESCAPE\", hl.dsp.exec_cmd(\"{cmd}\")) end"
    )) {
        return true;
    }
    // Hyprland without the Lua config can only unbind a key as a whole. Then Escape is taken
    // only when nobody else has it; otherwise Stop on the pill is the way.
    if hyprctl(&["binds"]).is_none_or(|b| has_plain_escape(&b)) {
        return false;
    }
    ok(hyprctl(&["keyword", "bind", &format!(",escape,exec,{cmd}")]))
}

/// Give Escape back to the apps: removes our binding and no other.
pub fn unbind_escape() -> bool {
    if eval(&format!(
        "if {ESC_HANDLE} then {ESC_HANDLE}:remove() {ESC_HANDLE} = nil end"
    )) {
        return true;
    }
    let ours = stop_command();
    match hyprctl(&["binds"]) {
        // Only when the plain Escape binding is ours.
        Some(b) if b.contains(&ours) => ok(hyprctl(&["keyword", "unbind", ",escape"])),
        _ => false,
    }
}

/// The monospace family of the desktop (what `omarchy-font-current` prints).
pub fn mono_font() -> Option<String> {
    let out = Command::new("fc-match")
        .args(["monospace", "-f", "%{family}\n"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let first = s.lines().next()?.split(',').next()?.trim().to_string();
    (!first.is_empty()).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_rules_name_our_namespaces() {
        let [blur, anim] = layer_rules_lua();
        assert_eq!(
            blur,
            "hl.layer_rule({ match = { namespace = \"^parachute-pill$\" }, blur = true, ignore_alpha = 0.3 })"
        );
        assert!(anim.contains("^(parachute-pill|parachute-aura|parachute-marks)$"));
        assert!(!anim.contains("blur"));
    }

    #[test]
    fn a_plain_escape_binding_is_found_and_one_with_a_modifier_is_not() {
        let with_mod = "bind\n\tmodmask: 64\n\tkey: ESCAPE\n\tdescription: System menu\n";
        let plain = "bind\n\tmodmask: 0\n\tsubmap: \n\tkey: Escape\n\tdescription: Superwhisper: cancel\n";
        assert!(!has_plain_escape(with_mod));
        assert!(has_plain_escape(&format!("{with_mod}\n{plain}")));
    }

    #[test]
    fn replies_with_errors_are_failures() {
        assert!(ok(Some("ok".into())));
        assert!(!ok(Some("error: nope".into())));
        assert!(!ok(None));
    }
}
