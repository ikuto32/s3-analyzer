//! Check the built-in demuxer (`s3::demux`, what the browser's review page reads recordings with)
//! against ffprobe: every video packet's time, size and key-frame mark, in decoding order, and the
//! seek positions.
//!
//!   cargo run --release --example demux_check -- VIDEO [VIDEO ...]

use std::process::Command;
use std::time::Instant;

use s3::demux;

struct Packet {
    pts: f64,
    size: u32,
    key: bool,
}

fn ffprobe_packets(path: &str) -> anyhow::Result<Vec<Packet>> {
    let out = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pts_time,size,flags", "-of", "csv=p=0"]).arg(path).output()?;
    let mut v = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let f: Vec<&str> = line.trim().split(',').collect();
        if f.len() < 3 {
            continue;
        }
        let (Ok(pts), Ok(size)) = (f[0].parse::<f64>(), f[1].parse::<u32>()) else { continue };
        v.push(Packet { pts, size, key: f[2].contains('K') });
    }
    Ok(v)
}

fn ffprobe_stream(path: &str) -> String {
    let out = Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,profile,level,width,height,pix_fmt:format=duration", "-of", "csv=p=0"]).arg(path).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

fn main() -> anyhow::Result<()> {
    let mut bad = 0;
    for path in std::env::args().skip(1) {
        let t0 = Instant::now();
        let file = std::fs::File::open(&path)?;
        let mut d = match demux::open(Box::new(file), None) {
            Ok(d) => d,
            Err(e) => {
                println!("{path}: cannot open: {e}");
                bad += 1;
                continue;
            }
        };
        let opened = t0.elapsed().as_secs_f64();
        let tr = d.track().clone();
        println!("{path}");
        println!("  {} {} {} {}x{} {:.3} s {:.3} fps {} frames, description {} bytes; opened in {:.3} s with {} reads{}", tr.container, tr.codec_name, tr.codec, tr.width, tr.height, tr.duration, tr.fps, tr.frames, tr.description.len(), opened, d.reads(), if d.hints().is_some() { " (index built by reading through)" } else { "" });
        let probe = ffprobe_stream(&path);
        println!("  ffprobe: {probe}");
        // (the last value ffprobe prints is the container's own length, "N/A" when it names none)
        let container_len: Option<f64> = probe.split_whitespace().last().and_then(|s| s.parse().ok());
        let want = ffprobe_packets(&path)?;
        let t1 = Instant::now();
        d.seek(f64::NEG_INFINITY)?;
        let mut n = 0usize;
        let (mut wrong_pts, mut wrong_size, mut wrong_key, mut bytes) = (0usize, 0usize, 0usize, 0u64);
        let mut first_bad: Option<String> = None;
        while let Some(s) = d.next()? {
            let len = d.data(&s)?.len();
            bytes += len as u64;
            if let Some(w) = want.get(n) {
                let (a, b, c) = ((s.pts - w.pts).abs() > 0.0015, s.size != w.size, s.key != w.key);
                wrong_pts += a as usize;
                wrong_size += b as usize;
                wrong_key += c as usize;
                if (a || b || c) && first_bad.is_none() {
                    first_bad = Some(format!("frame {n}: got pts {:.4} size {} key {}, ffprobe pts {:.4} size {} key {}", s.pts, s.size, s.key, w.pts, w.size, w.key));
                }
            }
            n += 1;
        }
        let read = t1.elapsed().as_secs_f64();
        let ok = n == want.len() && wrong_pts + wrong_size + wrong_key == 0;
        println!("  {} frames (ffprobe {}), {:.1} MB read in {:.2} s with {} reads; wrong pts {} size {} key {}  {}", n, want.len(), bytes as f64 / 1e6, read, d.reads(), wrong_pts, wrong_size, wrong_key, if ok { "OK" } else { "MISMATCH" });
        if let Some(b) = first_bad {
            println!("  first difference: {b}");
        }
        // seeks: every spot lands on the last key frame at or before it
        let keys: Vec<f64> = want.iter().filter(|p| p.key).map(|p| p.pts).collect();
        let mut seek_bad = 0;
        if !keys.is_empty() && tr.duration > 0.0 {
            for i in 0..40 {
                let t = tr.duration * i as f64 / 40.0;
                let expect = keys.iter().copied().filter(|k| *k <= t + 1e-6).fold(f64::NAN, f64::max);
                let expect = if expect.is_nan() { keys[0] } else { expect };
                let got = d.seek(t)?;
                let first = d.next()?.map(|s| (s.pts, s.key));
                if (got - expect).abs() > 0.0015 || first.map_or(true, |f| !f.1 || (f.0 - expect).abs() > 0.0015) {
                    seek_bad += 1;
                    if seek_bad == 1 {
                        println!("  seek {t:.3}: got {got:.4} (first frame {first:?}), key frame before is {expect:.4}");
                    }
                }
            }
        }
        println!("  seeks: {}", if seek_bad == 0 { "OK".to_string() } else { format!("{seek_bad} of 40 wrong") });
        // the length: the one the container names, as ffprobe reads it (it may lie past the last
        // frame: test/clips/h264.mkv names 92.955 s and ends at 91.933 s); a file that names none
        // (a recording cut off while it was written) is as long as its last frame's time
        let last = want.iter().map(|p| p.pts).fold(f64::NEG_INFINITY, f64::max);
        let (dur_ok, against) = match container_len {
            Some(len) => ((tr.duration - len).abs() < 0.2, format!("ffprobe's {len:.3} s")),
            None => (want.is_empty() || (tr.duration - last).abs() < 0.2, format!("the last frame's time {last:.3} s")),
        };
        if !ok || seek_bad > 0 || !dur_ok {
            if !dur_ok {
                println!("  the length {:.3} s differs from {against}", tr.duration);
            }
            bad += 1;
        }
    }
    if bad > 0 {
        println!("{bad} file(s) differ");
        std::process::exit(1);
    }
    Ok(())
}
