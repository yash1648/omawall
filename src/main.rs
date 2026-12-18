#[allow(warnings, clippy::all)]
mod av {
    include!(concat!(env!("OUT_DIR"), "/av.rs"));
}

mod display;
mod egl;
mod policy;
mod config;
mod decoder;
mod images;
mod playback;
mod render;

fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        None | Some("help" | "-h" | "--help") => {
            println!("omawall {}", env!("CARGO_PKG_VERSION"))
        }
        Some("version" | "--version") => println!("omawall {}", env!("CARGO_PKG_VERSION")),
        _ => {
            eprintln!("omawall: engine not yet wired up (scaffold)");
            std::process::exit(2);
        }
    }
}
