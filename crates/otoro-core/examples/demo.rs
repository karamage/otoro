//! Creates the demo workspace in the given directory (used to compare against the TS build).
fn main() {
    let dir = std::env::args().nth(1).expect("usage: demo <dir>");
    let started = std::time::Instant::now();
    otoro_core::demo::create_demo(std::path::Path::new(&dir), true, None, &mut |m| eprintln!("{m}")).unwrap();
    eprintln!("took {:?}", started.elapsed());
}
