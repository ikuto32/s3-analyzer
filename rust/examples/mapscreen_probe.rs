//! Map-screen template scores of images (checks rust/src/position/mapscreen.rs against
//! tools/scan_map_open.py): cargo run --release --example mapscreen_probe -- IMG...
fn main() -> anyhow::Result<()> {
    let m = s3::position::mapscreen::MapScreen::load()?;
    let mut total = 0.0;
    let mut n = 0;
    for p in std::env::args().skip(1) {
        let (f, _) = s3::frame::load_image(std::path::Path::new(&p))?;
        let t0 = std::time::Instant::now();
        let (c, s) = m.scores(&f);
        total += t0.elapsed().as_secs_f64();
        n += 1;
        println!("{c:.3} {s:.3} {} {p}", m.shown(&f));
    }
    if n > 0 {
        eprintln!("{:.1} ms per frame", 1000.0 * total / n as f64);
    }
    Ok(())
}
