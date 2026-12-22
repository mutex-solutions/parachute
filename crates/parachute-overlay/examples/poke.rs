//! Live-test helper: a virtual mouse. `poke click` presses the left button where the pointer
//! is (move it first with `hyprctl dispatch movecursor X Y`); `poke nudge` moves it one pixel.
//! Needs write access to /dev/uinput. Not part of the product.
use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode, RelativeAxisCode};
use std::thread::sleep;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let what = std::env::args().nth(1).unwrap_or_else(|| "click".into());
    let mut keys = AttributeSet::<KeyCode>::new();
    keys.insert(KeyCode::BTN_LEFT);
    let mut axes = AttributeSet::<RelativeAxisCode>::new();
    axes.insert(RelativeAxisCode::REL_X);
    axes.insert(RelativeAxisCode::REL_Y);
    let mut dev = VirtualDevice::builder()?
        .name("parachute-test-pointer")
        .with_keys(&keys)?
        .with_relative_axes(&axes)?
        .build()?;
    // The compositor needs a moment to adopt a new device.
    sleep(Duration::from_millis(600));
    let rel = |v| InputEvent::new(EventType::RELATIVE.0, RelativeAxisCode::REL_X.0, v);
    dev.emit(&[rel(1)])?;
    sleep(Duration::from_millis(60));
    dev.emit(&[rel(-1)])?;
    sleep(Duration::from_millis(250));
    if what == "click" {
        let key = |v| InputEvent::new(EventType::KEY.0, KeyCode::BTN_LEFT.0, v);
        dev.emit(&[key(1)])?;
        sleep(Duration::from_millis(70));
        dev.emit(&[key(0)])?;
        sleep(Duration::from_millis(200));
    }
    Ok(())
}
