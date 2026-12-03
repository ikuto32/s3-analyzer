//! MP4 / MOV: the video track's frames from the sample tables (`moov/trak/mdia/minf/stbl`), or
//! from the movie fragments (`moof/traf/trun`) of a fragmented file. A file that is both (OBS's
//! hybrid MP4: fragments while recording, a full index written at the end) is read by its tables.
//!
//! Times: a frame's presentation time is its decode time plus its composition offset, moved by the
//! track's edit list (the usual single edit that hides the B-frame delay, and a leading empty edit),
//! which is how ffmpeg and a browser's `<video>` count them.

use std::io;

use super::{bad, codec, last_at_or_before, Demuxer, Hints, Reader, Sample, Track, MAX_BLOCK};

struct Entry {
    offset: u64,
    size: u32,
    /// presentation time in track ticks (before the edit list)
    pts: i64,
    key: bool,
}

/// What `moov` says about the video track.
struct Header {
    track_id: u32,
    timescale: u32,
    /// the edit list: presentation tick that plays at `shift` seconds
    media_time: i64,
    shift: f64,
    /// `trex` defaults of a fragmented file
    default_duration: u32,
    default_size: u32,
    default_flags: u32,
    fragmented: bool,
}

enum Mode {
    Table { samples: Vec<Sample>, keys: Vec<usize>, pos: usize },
    Fragments { keys: Vec<(f64, u64)>, built: bool, next_moof: u64, cur: Vec<Sample>, pos: usize, skip_to_key: bool },
}

pub struct Mp4 {
    r: Reader,
    track: Track,
    head: Header,
    mode: Mode,
}

fn be32(b: &[u8], o: usize) -> io::Result<u32> {
    b.get(o..o + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]])).ok_or_else(|| bad("a box is cut short"))
}

fn be64(b: &[u8], o: usize) -> io::Result<u64> {
    b.get(o..o + 8).map(|x| u64::from_be_bytes([x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]])).ok_or_else(|| bad("a box is cut short"))
}

fn be16(b: &[u8], o: usize) -> io::Result<u16> {
    b.get(o..o + 2).map(|x| u16::from_be_bytes([x[0], x[1]])).ok_or_else(|| bad("a box is cut short"))
}

/// The boxes inside `b`: (type, payload).
fn boxes(b: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= b.len() {
        let mut size = u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as u64;
        let kind = [b[at + 4], b[at + 5], b[at + 6], b[at + 7]];
        let mut head = 8usize;
        if size == 1 {
            if at + 16 > b.len() {
                break;
            }
            size = u64::from_be_bytes([b[at + 8], b[at + 9], b[at + 10], b[at + 11], b[at + 12], b[at + 13], b[at + 14], b[at + 15]]);
            head = 16;
        } else if size == 0 {
            size = (b.len() - at) as u64;
        }
        // (a size that runs past its parent, or past what a number holds, ends the list)
        let Some(end) = (at as u64).checked_add(size).filter(|e| size >= head as u64 && *e <= b.len() as u64) else { break };
        let end = end as usize;
        out.push((kind, &b[at + head..end]));
        at = end;
    }
    out
}

fn find<'a>(b: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(b).into_iter().find(|(k, _)| k == kind).map(|(_, p)| p)
}

/// A top-level box of the file: (type, where it starts, payload start, where it ends).
fn top_box(r: &mut Reader, at: u64) -> io::Result<Option<([u8; 4], u64, u64, u64)>> {
    let len = r.len();
    if at + 8 > len {
        return Ok(None);
    }
    let h = r.bytes(at, 8)?;
    let mut size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
    let kind = [h[4], h[5], h[6], h[7]];
    let mut head = 8u64;
    if size == 1 {
        if at + 16 > len {
            return Ok(None);
        }
        size = r.u64(at + 8)?;
        head = 16;
    } else if size == 0 {
        size = len - at;
    }
    let end = at.checked_add(size).filter(|_| size >= head).ok_or_else(|| bad("a box with an impossible size"))?;
    // (a recording cut off while its last box was being written still has what came before)
    Ok(Some((kind, at, at + head, end.min(len))))
}

/// The codec, its description and the coded size from the first entry of `stsd`.
fn sample_entry(stsd: &[u8]) -> io::Result<(String, String, Vec<u8>, u32, u32)> {
    let entries = stsd.get(8..).ok_or_else(|| bad("stsd is cut short"))?;
    let (fourcc, e) = boxes(entries).into_iter().next().ok_or_else(|| bad("the video track has no sample entry"))?;
    let width = be16(e, 24)? as u32;
    let height = be16(e, 26)? as u32;
    let kids = e.get(78..).unwrap_or(&[]);
    let four = String::from_utf8_lossy(&fourcc).to_string();
    let no = |what: &str| bad(format!("the {four} track has no {what}"));
    let (name, codec, desc) = match &fourcc {
        b"avc1" | b"avc3" => {
            let c = find(kids, b"avcC").ok_or_else(|| no("avcC"))?;
            ("h264", codec::avc(c).ok_or_else(|| no("usable avcC"))?, c.to_vec())
        }
        b"hvc1" | b"hev1" => {
            let c = find(kids, b"hvcC").ok_or_else(|| no("hvcC"))?;
            ("hevc", codec::hevc(c, &four).ok_or_else(|| no("usable hvcC"))?, c.to_vec())
        }
        b"av01" => {
            let c = find(kids, b"av1C").ok_or_else(|| no("av1C"))?;
            ("av1", codec::av1(c).ok_or_else(|| no("usable av1C"))?, Vec::new())
        }
        b"vp09" => {
            let c = find(kids, b"vpcC").and_then(|c| c.get(4..)).ok_or_else(|| no("vpcC"))?;
            ("vp9", codec::vp9(c).ok_or_else(|| no("usable vpcC"))?, Vec::new())
        }
        b"vp08" => ("vp8", "vp8".to_string(), Vec::new()),
        _ => return Err(bad(format!("video codec {four} is not supported (H.264, HEVC, AV1, VP9 and VP8 are)"))),
    };
    Ok((name.to_string(), codec, desc, width, height))
}

/// The edit list as (presentation tick shown first, seconds before it shows).
fn edit_list(trak: &[u8], movie_timescale: u32) -> (i64, f64) {
    let Some(elst) = find(trak, b"edts").and_then(|e| find(e, b"elst")) else { return (0, 0.0) };
    let Ok(n) = be32(elst, 4) else { return (0, 0.0) };
    let v1 = elst.first() == Some(&1);
    let mut at = 8usize;
    let mut empty = 0u64;
    for _ in 0..n {
        let (dur, mt) = if v1 {
            let (Ok(d), Ok(m)) = (be64(elst, at), be64(elst, at + 8)) else { break };
            at += 20;
            (d, m as i64)
        } else {
            let (Ok(d), Ok(m)) = (be32(elst, at), be32(elst, at + 4)) else { break };
            at += 12;
            (d as u64, m as i32 as i64)
        };
        if mt < 0 {
            // an empty edit: the track starts later
            empty += dur;
        } else {
            return (mt, empty as f64 / movie_timescale.max(1) as f64);
        }
    }
    (0, empty as f64 / movie_timescale.max(1) as f64)
}

impl Mp4 {
    pub fn open(mut r: Reader, hints: Option<Hints>) -> io::Result<Mp4> {
        // the top-level boxes: `moov` (after the media data in most recordings) and the first `moof`
        let mut at = 0u64;
        let mut moov: Option<(u64, u64)> = None;
        let mut first_moof: Option<u64> = None;
        r.set_window(64 << 10);
        while let Some((kind, start, payload, end)) = top_box(&mut r, at)? {
            match &kind {
                b"moov" => moov = Some((payload, end)),
                b"moof" if first_moof.is_none() => first_moof = Some(start),
                _ => {}
            }
            // (with fragments known to follow, the header is all that is needed from here)
            if moov.is_some() && first_moof.is_some() {
                break;
            }
            if end <= at {
                break;
            }
            at = end;
        }
        let (ms, me) = moov.ok_or_else(|| bad("the file has no index (moov): the recording was not finished"))?;
        if me - ms > 1 << 30 {
            return Err(bad("the file's index is too large"));
        }
        let moov = r.bytes(ms, (me - ms) as usize)?.to_vec();
        let movie_timescale = find(&moov, b"mvhd").and_then(|m| if m.first() == Some(&1) { be32(m, 20).ok() } else { be32(m, 12).ok() }).unwrap_or(1000);
        // the first video track
        let mut found = None;
        for (kind, trak) in boxes(&moov) {
            if &kind != b"trak" {
                continue;
            }
            let Some(mdia) = find(trak, b"mdia") else { continue };
            let is_video = find(mdia, b"hdlr").and_then(|h| h.get(8..12)).map_or(false, |h| h == b"vide");
            if is_video {
                found = Some((trak, mdia));
                break;
            }
        }
        let (trak, mdia) = found.ok_or_else(|| bad("the file has no video track"))?;
        let tkhd = find(trak, b"tkhd").ok_or_else(|| bad("the video track has no header"))?;
        let track_id = if tkhd.first() == Some(&1) { be32(tkhd, 20)? } else { be32(tkhd, 12)? };
        let mdhd = find(mdia, b"mdhd").ok_or_else(|| bad("the video track has no media header"))?;
        let timescale = if mdhd.first() == Some(&1) { be32(mdhd, 20)? } else { be32(mdhd, 12)? };
        if timescale == 0 {
            return Err(bad("the video track has no time scale"));
        }
        let stbl = find(mdia, b"minf").and_then(|m| find(m, b"stbl")).ok_or_else(|| bad("the video track has no sample table"))?;
        let (codec_name, codec, description, width, height) = sample_entry(find(stbl, b"stsd").ok_or_else(|| bad("the video track has no sample description"))?)?;
        let (media_time, shift) = edit_list(trak, movie_timescale);
        let mut head = Header { track_id, timescale, media_time, shift, default_duration: 0, default_size: 0, default_flags: 0, fragmented: false };
        if let Some(mvex) = find(&moov, b"mvex") {
            for (k, t) in boxes(mvex) {
                if &k == b"trex" && be32(t, 4).ok() == Some(track_id) {
                    head.default_duration = be32(t, 12).unwrap_or(0);
                    head.default_size = be32(t, 16).unwrap_or(0);
                    head.default_flags = be32(t, 20).unwrap_or(0);
                    head.fragmented = true;
                }
            }
        }
        let mut track = Track { container: "mp4".into(), codec_name, codec, description, width, height, ..Default::default() };
        let mut entries = table(stbl, r.len())?;
        // a recording cut short (copied in part, the disk full) has the frames before the cut: the
        // video ends at the first frame whose bytes are not all there
        let whole = entries.iter().position(|e| !within(e.offset, e.size, r.len())).unwrap_or(entries.len());
        entries.truncate(whole);
        let mode = if !entries.is_empty() {
            let secs = |p: i64| (p - head.media_time) as f64 / head.timescale as f64 + head.shift;
            let samples: Vec<Sample> = entries.iter().map(|e| Sample { pts: secs(e.pts), key: e.key, offset: e.offset, size: e.size }).collect();
            let keys: Vec<usize> = (0..samples.len()).filter(|&i| samples[i].key).collect();
            if keys.is_empty() {
                return Err(bad("the video has no key frame"));
            }
            let first = samples.iter().map(|s| s.pts).fold(f64::INFINITY, f64::min);
            let last = samples.iter().map(|s| s.pts).fold(f64::NEG_INFINITY, f64::max);
            track.frames = samples.len() as u64;
            // (the last frame lasts as long as the others do on average)
            let per = if samples.len() > 1 { (last - first) / (samples.len() - 1) as f64 } else { 0.0 };
            track.duration = last + per;
            track.fps = if per > 0.0 { 1.0 / per } else { 0.0 };
            Mode::Table { samples, keys, pos: 0 }
        } else if head.fragmented {
            let start = first_moof.ok_or_else(|| bad("the file has neither frames nor fragments"))?;
            let mut m = Mode::Fragments { keys: Vec::new(), built: false, next_moof: start, cur: Vec::new(), pos: 0, skip_to_key: false };
            if let (Mode::Fragments { keys, .. }, Some(h)) = (&mut m, hints) {
                *keys = h.keys;
                track.duration = h.duration;
            }
            m
        } else {
            return Err(bad("the video track is empty"));
        };
        let mut me = Mp4 { r, track, head, mode };
        if let Mode::Fragments { keys, .. } = &me.mode {
            if keys.is_empty() {
                me.index_fragments()?;
            }
        }
        // frames are read a few megabytes at a time from here on
        me.r.set_window(4 << 20);
        Ok(me)
    }

    /// Read through a fragmented file once: every fragment that starts with a key frame, and the
    /// video's length.
    fn index_fragments(&mut self) -> io::Result<()> {
        let Mode::Fragments { next_moof, .. } = &self.mode else { return Ok(()) };
        let mut at = *next_moof;
        let mut keys = Vec::new();
        let mut end_time = 0f64;
        let mut frames = 0u64;
        self.r.set_window(64 << 10);
        while let Some((kind, start, payload, end)) = top_box(&mut self.r, at)? {
            if &kind == b"moof" {
                let b = moof_bytes(&mut self.r, payload, end)?;
                let ss = fragment(&b, start, &self.head, self.r.len())?;
                if let Some(f) = ss.first() {
                    if f.0.key {
                        keys.push((f.0.pts, start));
                    }
                }
                for (s, dur) in &ss {
                    end_time = end_time.max(s.pts + dur);
                }
                frames += ss.len() as u64;
            }
            if end <= at {
                break;
            }
            at = end;
        }
        if keys.is_empty() {
            return Err(bad("the video has no fragment that starts with a key frame"));
        }
        self.track.duration = end_time;
        self.track.frames = frames;
        self.track.fps = if end_time > 0.0 { frames as f64 / end_time } else { 0.0 };
        if let Mode::Fragments { keys: k, built, .. } = &mut self.mode {
            *k = keys;
            *built = true;
        }
        Ok(())
    }

    /// The next fragment's frames of the video track (false at the end of the file).
    fn load_fragment(&mut self) -> io::Result<bool> {
        loop {
            let Mode::Fragments { next_moof, .. } = &self.mode else { return Ok(false) };
            let at = *next_moof;
            let Some((kind, start, payload, end)) = top_box(&mut self.r, at)? else { return Ok(false) };
            if end <= at {
                return Ok(false);
            }
            let mut got = None;
            if &kind == b"moof" {
                let b = moof_bytes(&mut self.r, payload, end)?;
                got = Some(fragment(&b, start, &self.head, self.r.len())?);
            }
            let Mode::Fragments { next_moof, cur, pos, .. } = &mut self.mode else { return Ok(false) };
            *next_moof = end;
            if let Some(ss) = got {
                if !ss.is_empty() {
                    *cur = ss.into_iter().map(|x| x.0).collect();
                    *pos = 0;
                    return Ok(true);
                }
            }
        }
    }
}

/// Whether a frame of `size` bytes at `offset` can be read from a file of `len` bytes: all of it
/// inside the file, and no larger than a frame can be.
fn within(offset: u64, size: u32, len: u64) -> bool {
    size as u64 <= MAX_BLOCK && offset.checked_add(size as u64).map_or(false, |end| end <= len)
}

/// A `moof`'s payload (a copy: the reader's window moves on).
fn moof_bytes(r: &mut Reader, payload: u64, end: u64) -> io::Result<Vec<u8>> {
    if end - payload > MAX_BLOCK {
        return Err(bad("a movie fragment's index is too large"));
    }
    Ok(r.bytes(payload, (end - payload) as usize)?.to_vec())
}

/// The sample tables as frames in decoding order (empty: a fragmented file's empty tables).
/// `file_len`: the file's length, which bounds how many frames the tables can honestly list.
fn table(stbl: &[u8], file_len: u64) -> io::Result<Vec<Entry>> {
    let Some(stsz) = find(stbl, b"stsz") else { return Ok(Vec::new()) };
    let fixed = be32(stsz, 4)?;
    let n = be32(stsz, 8)? as usize;
    // The count is the file's word, and memory is taken for it below. With a size for each frame
    // the table must be long enough to hold them; with one size for all, no more frames than fit
    // in the file can be there (a file cut short: the frames before the cut are read).
    if fixed == 0 && n > (stsz.len() - 12) / 4 {
        return Err(bad("the frame size table is cut short"));
    }
    let n = if fixed != 0 { (n as u64).min(file_len / fixed as u64) as usize } else { n };
    if n == 0 {
        return Ok(Vec::new());
    }
    let size = |i: usize| -> u32 { if fixed != 0 { fixed } else { u32::from_be_bytes([stsz[12 + i * 4], stsz[13 + i * 4], stsz[14 + i * 4], stsz[15 + i * 4]]) } };
    // chunk offsets
    let (co, wide) = match (find(stbl, b"stco"), find(stbl, b"co64")) {
        (Some(c), _) => (c, false),
        (None, Some(c)) => (c, true),
        _ => return Err(bad("the video track has no chunk offsets")),
    };
    let chunks = be32(co, 4)? as usize;
    let chunk_at = |c: usize| -> io::Result<u64> { if wide { be64(co, 8 + c * 8) } else { be32(co, 8 + c * 4).map(|v| v as u64) } };
    let stsc = find(stbl, b"stsc").ok_or_else(|| bad("the video track has no chunk table"))?;
    let runs = be32(stsc, 4)? as usize;
    let mut out: Vec<Entry> = Vec::new();
    out.try_reserve_exact(n).map_err(|_| bad("the video has too many frames for this machine's memory"))?;
    let mut i = 0usize;
    for k in 0..runs {
        let first = be32(stsc, 8 + k * 12)? as usize;
        let per = be32(stsc, 12 + k * 12)? as usize;
        let until = if k + 1 < runs { be32(stsc, 8 + (k + 1) * 12)? as usize } else { chunks + 1 };
        if first == 0 || until < first {
            return Err(bad("the chunk table is out of order"));
        }
        for c in first..until.min(chunks + 1) {
            let mut off = chunk_at(c - 1)?;
            for _ in 0..per {
                if i >= n {
                    break;
                }
                let s = size(i);
                out.push(Entry { offset: off, size: s, pts: 0, key: false });
                // (an offset past what a number holds is past the file: `open` ends the video there)
                off = off.saturating_add(s as u64);
                i += 1;
            }
        }
    }
    if out.len() != n {
        return Err(bad(format!("the tables list {} frames but place {}", n, out.len())));
    }
    // decode times
    let stts = find(stbl, b"stts").ok_or_else(|| bad("the video track has no time table"))?;
    let mut dts = 0i64;
    let mut i = 0usize;
    for k in 0..be32(stts, 4)? as usize {
        let count = be32(stts, 8 + k * 8)? as usize;
        let delta = be32(stts, 12 + k * 8)? as i64;
        for _ in 0..count {
            if i >= n {
                break;
            }
            out[i].pts = dts;
            dts = dts.wrapping_add(delta);
            i += 1;
        }
    }
    // composition offsets (signed in practice whatever the version says)
    if let Some(ctts) = find(stbl, b"ctts") {
        let mut i = 0usize;
        for k in 0..be32(ctts, 4)? as usize {
            let count = be32(ctts, 8 + k * 8)? as usize;
            let off = be32(ctts, 12 + k * 8)? as i32 as i64;
            for _ in 0..count {
                if i >= n {
                    break;
                }
                out[i].pts = out[i].pts.wrapping_add(off);
                i += 1;
            }
        }
    }
    // key frames (no table: every frame is one)
    match find(stbl, b"stss") {
        Some(stss) => {
            for k in 0..be32(stss, 4)? as usize {
                let s = be32(stss, 8 + k * 4)? as usize;
                if s >= 1 && s <= n {
                    out[s - 1].key = true;
                }
            }
        }
        None => out.iter_mut().for_each(|e| e.key = true),
    }
    Ok(out)
}

/// One `moof`'s frames of the video track: (frame, its duration in seconds). A frame whose bytes
/// are not all inside the file (`file_len` bytes: a recording cut inside its last fragment) ends
/// the list: the video ends there.
fn fragment(moof: &[u8], moof_start: u64, h: &Header, file_len: u64) -> io::Result<Vec<(Sample, f64)>> {
    let mut out = Vec::new();
    for (kind, traf) in boxes(moof) {
        if &kind != b"traf" {
            continue;
        }
        let Some(tfhd) = find(traf, b"tfhd") else { continue };
        if be32(tfhd, 4)? != h.track_id {
            continue;
        }
        let flags = be32(tfhd, 0)? & 0xff_ffff;
        let mut at = 8usize;
        let mut base = moof_start;
        if flags & 0x1 != 0 {
            base = be64(tfhd, at)?;
            at += 8;
        }
        if flags & 0x2 != 0 {
            at += 4;
        }
        let mut def_dur = h.default_duration;
        let mut def_size = h.default_size;
        let mut def_flags = h.default_flags;
        if flags & 0x8 != 0 {
            def_dur = be32(tfhd, at)?;
            at += 4;
        }
        if flags & 0x10 != 0 {
            def_size = be32(tfhd, at)?;
            at += 4;
        }
        if flags & 0x20 != 0 {
            def_flags = be32(tfhd, at)?;
        }
        let mut dts = match find(traf, b"tfdt") {
            Some(t) if t.first() == Some(&1) => be64(t, 4)? as i64,
            Some(t) => be32(t, 4)? as i64,
            None => 0,
        };
        // frames follow each other from the run's data offset; a run without one goes on where the
        // run before ended
        let mut next_data = base;
        for (k, trun) in boxes(traf) {
            if &k != b"trun" {
                continue;
            }
            let tf = be32(trun, 0)? & 0xff_ffff;
            let n = be32(trun, 4)? as usize;
            let mut at = 8usize;
            let mut data = next_data;
            if tf & 0x1 != 0 {
                data = (base as i64 + be32(trun, at)? as i32 as i64) as u64;
                at += 4;
            }
            let mut first_flags = None;
            if tf & 0x4 != 0 {
                first_flags = Some(be32(trun, at)?);
                at += 4;
            }
            // The count is the file's word. With fields for each frame the run must be long enough
            // to hold them; without any, every frame has the default size, and no more of them
            // than fit in the file can be there.
            let per = (tf & 0xf00).count_ones() as usize;
            if per > 0 && n > trun.len().saturating_sub(at) / (4 * per) {
                return Err(bad("a fragment's frame list is cut short"));
            }
            if per == 0 && def_size == 0 && n > 0 {
                return Err(bad("a fragment lists frames of no size"));
            }
            let n = if per == 0 { (n as u64).min(file_len / def_size.max(1) as u64) as usize } else { n };
            out.try_reserve(n).map_err(|_| bad("a fragment has too many frames for this machine's memory"))?;
            for i in 0..n {
                let mut dur = def_dur;
                let mut size = def_size;
                let mut sf = if i == 0 { first_flags.unwrap_or(def_flags) } else { def_flags };
                let mut cto = 0i64;
                if tf & 0x100 != 0 {
                    dur = be32(trun, at)?;
                    at += 4;
                }
                if tf & 0x200 != 0 {
                    size = be32(trun, at)?;
                    at += 4;
                }
                if tf & 0x400 != 0 {
                    sf = be32(trun, at)?;
                    at += 4;
                }
                if tf & 0x800 != 0 {
                    cto = be32(trun, at)? as i32 as i64;
                    at += 4;
                }
                // sample_is_non_sync_sample, or sample_depends_on = 2 (depends on no other frame)
                let key = sf & 0x1_0000 == 0 || (sf >> 24) & 3 == 2;
                if !within(data, size, file_len) {
                    return Ok(out);
                }
                let pts = (dts.wrapping_add(cto).wrapping_sub(h.media_time)) as f64 / h.timescale as f64 + h.shift;
                out.push((Sample { pts, key, offset: data, size }, dur as f64 / h.timescale as f64));
                data += size as u64;
                dts = dts.wrapping_add(dur as i64);
            }
            next_data = data;
        }
    }
    Ok(out)
}

impl Demuxer for Mp4 {
    fn track(&self) -> &Track {
        &self.track
    }

    fn seek(&mut self, t: f64) -> io::Result<f64> {
        match &mut self.mode {
            Mode::Table { samples, keys, pos } => {
                // key frames come in order of time
                let k = keys.partition_point(|&i| samples[i].pts <= t + 1e-6).saturating_sub(1);
                *pos = keys[k];
                Ok(samples[*pos].pts)
            }
            Mode::Fragments { keys, next_moof, cur, pos, skip_to_key, .. } => {
                let k = last_at_or_before(keys, t);
                let (kt, at) = keys.get(k).copied().ok_or_else(|| bad("the video has no key frame"))?;
                *next_moof = at;
                cur.clear();
                *pos = 0;
                *skip_to_key = true;
                Ok(kt)
            }
        }
    }

    fn next(&mut self) -> io::Result<Option<Sample>> {
        loop {
            match &mut self.mode {
                Mode::Table { samples, pos, .. } => {
                    let s = samples.get(*pos).copied();
                    *pos += 1;
                    return Ok(s);
                }
                Mode::Fragments { cur, pos, skip_to_key, .. } => {
                    if let Some(s) = cur.get(*pos).copied() {
                        *pos += 1;
                        if *skip_to_key && !s.key {
                            continue;
                        }
                        *skip_to_key = false;
                        return Ok(Some(s));
                    }
                }
            }
            if !self.load_fragment()? {
                return Ok(None);
            }
        }
    }

    fn data(&mut self, s: &Sample) -> io::Result<&[u8]> {
        if s.size as u64 > MAX_BLOCK {
            return Err(bad("a frame of impossible size"));
        }
        self.r.bytes(s.offset, s.size as usize)
    }

    fn key_before(&mut self, t: f64) -> Option<f64> {
        match &self.mode {
            Mode::Table { samples, keys, .. } => Some(samples[keys[keys.partition_point(|&i| samples[i].pts <= t + 1e-6).saturating_sub(1)]].pts),
            Mode::Fragments { keys, .. } => keys.get(last_at_or_before(keys, t)).map(|k| k.0),
        }
    }

    fn hints(&self) -> Option<Hints> {
        match &self.mode {
            Mode::Fragments { keys, built: true, .. } => Some(Hints { keys: keys.clone(), duration: self.track.duration }),
            _ => None,
        }
    }

    fn reads(&self) -> u64 {
        self.r.reads
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    fn full(v: u8, body: &[u8]) -> Vec<u8> {
        let mut p = vec![v, 0, 0, 0];
        p.extend_from_slice(body);
        p
    }

    fn u32s(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_be_bytes()).collect()
    }

    /// The sample description of the tiny files: H.264, 1280x720.
    fn stsd() -> Vec<u8> {
        let mut entry = vec![0u8; 78];
        entry[24..26].copy_from_slice(&1280u16.to_be_bytes());
        entry[26..28].copy_from_slice(&720u16.to_be_bytes());
        entry.extend(bx(b"avcC", &[1, 0x64, 0, 0x1f, 0xff, 0xe0, 0]));
        bx(b"stsd", &full(0, &[u32s(&[1]), bx(b"avc1", &entry)].concat()))
    }

    /// A tiny MP4: 6 frames of 10 bytes in two chunks, 30 fps (timescale 30), B-frame order
    /// I P B B P B with the usual edit list, key frames 1 and 5.
    fn tiny() -> Vec<u8> {
        // the media data follows ftyp (24 bytes) and mdat's header: chunk 1 at 32, chunk 2 at 80
        tiny_with(&[10, 6], &[2, 32, 80], &[])
    }

    /// `tiny` with its frame size table (`stsz`: the size of every frame, their count) and chunk
    /// offsets (`stco`: count, offsets) as given, and `extra` bytes after the track in `moov`.
    fn tiny_with(stsz: &[u32], stco: &[u32], extra: &[u8]) -> Vec<u8> {
        let stsd = stsd();
        let stts = bx(b"stts", &full(0, &u32s(&[1, 6, 1])));
        // decode order I P B B P B; presentation 0 3 1 2 5 4 (+1 tick of delay)
        let ctts = bx(b"ctts", &full(0, &u32s(&[6, 1, 1, 1, 3, 1, 0, 1, 0, 1, 2, 1, 0])));
        let stss = bx(b"stss", &full(0, &u32s(&[2, 1, 5])));
        let stsc = bx(b"stsc", &full(0, &u32s(&[1, 1, 4, 1])));
        let stsz = bx(b"stsz", &full(0, &u32s(stsz)));
        let stco = bx(b"stco", &full(0, &u32s(stco)));
        let stbl = bx(b"stbl", &[stsd, stts, ctts, stss, stsc, stsz, stco].concat());
        let minf = bx(b"minf", &stbl);
        let mdhd = bx(b"mdhd", &full(0, &u32s(&[0, 0, 30, 6, 0])));
        let hdlr = bx(b"hdlr", &full(0, &[&u32s(&[0])[..], b"vide", &[0u8; 13][..]].concat()));
        let mdia = bx(b"mdia", &[mdhd, hdlr, minf].concat());
        let tkhd = bx(b"tkhd", &full(0, &u32s(&[0, 0, 1, 0, 6])));
        let elst = bx(b"elst", &full(0, &u32s(&[1, 200, 1, 0x0001_0000])));
        let trak = bx(b"trak", &[tkhd, bx(b"edts", &elst), mdia].concat());
        let mvhd = bx(b"mvhd", &full(0, &u32s(&[0, 0, 1000, 200])));
        let moov = bx(b"moov", &[&mvhd[..], &trak[..], extra].concat());
        let mut f = bx(b"ftyp", b"isom\0\0\0\0isomavc1");
        assert_eq!(f.len(), 24);
        let mut media = Vec::new();
        for i in 0..4u8 {
            media.extend_from_slice(&[i; 10]);
        }
        media.extend_from_slice(&[0xee; 8]); // (audio between the chunks)
        for i in 4..6u8 {
            media.extend_from_slice(&[i; 10]);
        }
        f.extend(bx(b"mdat", &media));
        f.extend(moov);
        f
    }

    #[test]
    fn frames_from_the_sample_tables() {
        let mut d = Mp4::open(Reader::new(Box::new(tiny())), None).unwrap();
        let t = d.track().clone();
        assert_eq!((t.codec.as_str(), t.width, t.height, t.frames), ("avc1.64001f", 1280, 720, 6));
        assert!((t.fps - 30.0).abs() < 1e-6 && (t.duration - 0.2).abs() < 1e-6);
        let mut got = Vec::new();
        while let Some(s) = d.next().unwrap() {
            let b = d.data(&s).unwrap().to_vec();
            got.push(((s.pts * 30.0).round() as i32, s.key, b[0], b.len()));
        }
        assert_eq!(got, vec![(0, true, 0, 10), (3, false, 1, 10), (1, false, 2, 10), (2, false, 3, 10), (5, true, 4, 10), (4, false, 5, 10)]);
        // a seek goes back to the key frame before
        assert!((d.seek(0.1).unwrap() - 0.0).abs() < 1e-9);
        assert_eq!(d.next().unwrap().unwrap().offset, 32);
        assert!((d.seek(5.0 / 30.0).unwrap() - 5.0 / 30.0).abs() < 1e-9);
        assert_eq!(d.next().unwrap().unwrap().offset, 80);
        assert_eq!(d.key_before(0.15), Some(0.0));
        assert!(d.hints().is_none());
    }

    #[test]
    fn a_file_without_an_index_is_refused() {
        let mut f = bx(b"ftyp", b"isom\0\0\0\0isomavc1");
        f.extend(bx(b"mdat", &[0u8; 100]));
        assert!(Mp4::open(Reader::new(Box::new(f)), None).is_err());
    }

    fn open(f: Vec<u8>) -> io::Result<Mp4> {
        Mp4::open(Reader::new(Box::new(f)), None)
    }

    fn all(d: &mut Mp4) -> Vec<(i32, bool, u8)> {
        let mut got = Vec::new();
        while let Some(s) = d.next().unwrap() {
            let b = d.data(&s).unwrap().to_vec();
            got.push(((s.pts * 30.0).round() as i32, s.key, b[0]));
        }
        got
    }

    /// A box whose 64-bit size runs past what a number holds ends the list of boxes; it used to
    /// pass the bound check by wrapping around and panic in the slice.
    #[test]
    fn a_box_with_a_size_past_all_numbers_is_no_box() {
        let evil = [&[0, 0, 0, 1][..], b"free", &[0xff; 8][..]].concat();
        let mvhd = bx(b"mvhd", &[0u8; 20]);
        let inside = [&mvhd[..], &evil[..], &bx(b"udta", &[1, 2, 3])[..]].concat();
        let got = boxes(&inside);
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0].0, b"mvhd");
        // (the same box after the track: the file still opens, the box is not read)
        let mut d = open(tiny_with(&[10, 6], &[2, 32, 80], &evil)).unwrap();
        assert_eq!(all(&mut d).len(), 6);
        // at the top of the file it is an error, not a wrapped position
        let mut f = bx(b"ftyp", b"isom\0\0\0\0isomavc1");
        f.extend(&evil);
        f.extend(bx(b"mdat", &[0u8; 32]));
        assert!(open(f).is_err());
    }

    /// The frame count is the file's word: one that the tables or the file cannot hold is not
    /// taken for the size of an allocation.
    #[test]
    fn a_frame_count_the_file_cannot_hold_is_not_believed() {
        // one size for all frames and 2^28 of them: only as many as fit in the file are looked for
        // (and the tables place 6: an error, not 6 GB)
        assert!(open(tiny_with(&[10, 0x1000_0000], &[2, 32, 80], &[])).is_err());
        // a size for each frame, more of them than the table is long
        assert!(open(tiny_with(&[0, 0x4000_0000, 10, 10, 10, 10, 10, 10], &[2, 32, 80], &[])).is_err());
        // (the same table with its true count reads as before)
        let mut d = open(tiny_with(&[0, 6, 10, 10, 10, 10, 10, 10], &[2, 32, 80], &[])).unwrap();
        assert_eq!(all(&mut d).len(), 6);
    }

    /// A recording cut short (copied in part): the video is the frames whose bytes are all there.
    #[test]
    fn a_file_cut_short_ends_at_the_first_frame_that_is_not_whole() {
        // the second chunk moved to the file's last 15 bytes: its first frame fits, the next does not
        let len = tiny().len() as u32;
        let mut d = open(tiny_with(&[10, 6], &[2, 32, len - 15], &[])).unwrap();
        assert_eq!(d.track().frames, 5);
        let got = all(&mut d);
        assert_eq!(got.iter().map(|g| (g.0, g.1)).collect::<Vec<_>>(), vec![(0, true), (3, false), (1, false), (2, false), (5, true)]);
        // nothing left of the second chunk: the first is the video
        let mut d = open(tiny_with(&[10, 6], &[2, 32, len - 5], &[])).unwrap();
        assert_eq!(all(&mut d).len(), 4);
        // nothing at all: no video
        assert!(open(tiny_with(&[10, 6], &[2, len, len], &[])).is_err());
    }

    /// A tiny fragmented MP4: an index without frames (frames of `def_size` bytes, one tick long
    /// and no key frames unless a run says otherwise), then one fragment with the run
    /// `trun(data offset)` (its payload; the offset is from the fragment's start to `media`).
    fn tiny_fragmented(def_size: u32, trun: impl Fn(u32) -> Vec<u8>, media: &[u8]) -> Vec<u8> {
        let none = |k: &[u8; 4], body: &[u32]| bx(k, &full(0, &u32s(body)));
        let stbl = bx(b"stbl", &[stsd(), none(b"stts", &[0]), none(b"stsc", &[0]), none(b"stsz", &[0, 0]), none(b"stco", &[0])].concat());
        let mdhd = bx(b"mdhd", &full(0, &u32s(&[0, 0, 30, 0, 0])));
        let hdlr = bx(b"hdlr", &full(0, &[&u32s(&[0])[..], b"vide", &[0u8; 13][..]].concat()));
        let mdia = bx(b"mdia", &[mdhd, hdlr, bx(b"minf", &stbl)].concat());
        let trak = bx(b"trak", &[bx(b"tkhd", &full(0, &u32s(&[0, 0, 1, 0, 0]))), mdia].concat());
        let trex = bx(b"trex", &full(0, &u32s(&[1, 1, 1, def_size, 0x0001_0000])));
        let moov = bx(b"moov", &[bx(b"mvhd", &full(0, &u32s(&[0, 0, 1000, 0]))), trak, bx(b"mvex", &trex)].concat());
        let moof = |offset: u32| {
            let traf = bx(b"traf", &[bx(b"tfhd", &full(0, &u32s(&[1]))), bx(b"tfdt", &full(0, &u32s(&[0]))), bx(b"trun", &trun(offset))].concat());
            bx(b"moof", &[bx(b"mfhd", &full(0, &u32s(&[1]))), traf].concat())
        };
        let moof = moof(moof(0).len() as u32 + 8);
        let mut f = bx(b"ftyp", b"isom\0\0\0\0isomavc1");
        f.extend(moov);
        f.extend(moof);
        f.extend(bx(b"mdat", media));
        f
    }

    /// A run with its data offset, the first frame's flags (a key frame) and a size for each frame.
    fn run_of(sizes: &[u32]) -> impl Fn(u32) -> Vec<u8> + '_ {
        move |offset| [&[0, 0, 0x02, 0x05][..], &u32s(&[sizes.len() as u32, offset, 0x0200_0000])[..], &u32s(sizes)[..]].concat()
    }

    #[test]
    fn frames_from_a_fragment_and_a_fragment_cut_short() {
        let media: Vec<u8> = [[1u8; 10], [2; 10], [3; 10]].concat();
        let whole = tiny_fragmented(10, run_of(&[10, 10, 10]), &media);
        let mut d = open(whole.clone()).unwrap();
        assert_eq!(d.track().frames, 3);
        assert!((d.track().duration - 0.1).abs() < 1e-9);
        assert_eq!(all(&mut d), vec![(0, true, 1), (1, false, 2), (2, false, 3)]);
        assert_eq!(d.hints().unwrap().keys.len(), 1);
        // the recording stopped inside the last frame: the fragment's index is whole, the frame is
        // not. The video ends before it (the reading used to fail when it came to that frame).
        let mut d = open(whole[..whole.len() - 5].to_vec()).unwrap();
        assert_eq!(d.track().frames, 2);
        assert_eq!(all(&mut d), vec![(0, true, 1), (1, false, 2)]);
        // not even the first frame is whole: no video
        assert!(open(whole[..whole.len() - 25].to_vec()).is_err());
    }

    /// A run's frame count is the file's word too.
    #[test]
    fn a_run_cannot_list_more_frames_than_it_or_the_file_holds() {
        let media = [7u8; 30];
        // a size for each frame, 2^32 - 1 of them in a run that holds three
        let f = tiny_fragmented(10, |o| [&[0, 0, 0x02, 0x05][..], &u32s(&[u32::MAX, o, 0x0200_0000, 10, 10, 10])[..]].concat(), &media);
        assert!(open(f).is_err());
        // no field for each frame (all of the default size), 2^32 - 1 of them: as many as fit in
        // the file are taken, not four billion
        let f = tiny_fragmented(10, |o| [&[0, 0, 0, 0x05][..], &u32s(&[u32::MAX, o, 0x0200_0000])[..]].concat(), &media);
        let mut d = open(f).unwrap();
        assert_eq!(all(&mut d), vec![(0, true, 7), (1, false, 7), (2, false, 7)]);
        // frames of no size at all are no frames
        let f = tiny_fragmented(0, |o| [&[0, 0, 0, 0x05][..], &u32s(&[3, o, 0x0200_0000])[..]].concat(), &media);
        assert!(open(f).is_err());
    }
}
