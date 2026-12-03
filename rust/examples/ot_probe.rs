//! Print the overtime gauge (延長中! box: which team's colour, how full) and the team colours over a
//! stretch of a recording:
//! cargo run --release --example ot_probe -- VIDEO START END [FPS]
use std::path::Path;

use s3::ffmpeg::{DecodeOptions, VideoSource};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let video = Path::new(&args[1]);
    let (start, end): (f64, f64) = (args[2].parse()?, args[3].parse()?);
    let fps: f64 = args.get(4).map(|v| v.parse().unwrap()).unwrap_or(2.0);
    let layout = s3::hud::Layout::default();
    let o = DecodeOptions { fps, start, end: Some(end), width: Some(1280), skip_noref: true, ..Default::default() };
    for (t, f) in VideoSource::open_with(video, &o)? {
        let teams = s3::icon_state::team_colors(&f, &layout);
        let timer_box = f.crop(layout.timer);
        let ot = s3::detectors::overtime_text(&timer_box);
        let g = s3::detectors::overtime_gauge(&f, teams);
        println!("{t:8.1}  overtime {}  gauge {:?}  teams {:?}", if ot { "yes" } else { "no " }, g.map(|(s, v)| (s, (v * 100.0).round() / 100.0)), teams);
    }
    Ok(())
}
