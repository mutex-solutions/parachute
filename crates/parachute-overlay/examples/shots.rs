//! Write PNGs of every pill state: `cargo run -p parachute-overlay --example shots -- DIR [colors.toml]`.
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(args.get(1).map_or("shots", String::as_str));
    let mut theme = match args.get(2) {
        Some(p) => {
            parachute_overlay::theme::Theme::from_colors_toml("file", &std::fs::read_to_string(p)?, false)
        }
        None => parachute_overlay::theme::load(),
    };
    theme.font = parachute_overlay::hypr::mono_font();
    for f in parachute_overlay::shots::write(&dir, &theme, 2.0)? {
        println!("{}", f.display());
    }
    Ok(())
}
