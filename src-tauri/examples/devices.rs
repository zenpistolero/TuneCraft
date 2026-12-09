//! Headless check: prints the audio output devices, no window needed.
//! Run with: cargo run --example devices

fn main() {
    match tunecraft_lib::audio::list_output_devices() {
        Ok(devices) if devices.is_empty() => println!("No audio output devices found."),
        Ok(devices) => {
            println!("TuneCraft {}", env!("CARGO_PKG_VERSION"));
            for d in devices {
                println!(
                    "{}{}",
                    d.name,
                    if d.is_default { "  [default]" } else { "" }
                );
            }
        }
        Err(e) => {
            eprintln!("Audio error: {e}");
            std::process::exit(1);
        }
    }
}
