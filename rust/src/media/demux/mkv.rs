//! Matroska / WebM (what OBS records by default, and what a browser's MediaRecorder writes): the
//! video track's frames from the clusters' blocks. Seeking uses the file's Cues (one per key
//! frame); a file without them (a recording cut off, a live WebM) is read through once to find its
//! key frames, and that index is handed to the other workers (`Hints`).

use std::io;

use super::{bad, codec, last_at_or_before, Demuxer, Hints, Reader, Sample, Track, MAX_BLOCK};

const ID_EBML: u32 = 0x1A45_DFA3;
const ID_SEGMENT: u32 = 0x1853_8067;
const ID_SEEKHEAD: u32 = 0x114D_9B74;
const ID_SEEK: u32 = 0x4DBB;
const ID_SEEKID: u32 = 0x53AB;
const ID_SEEKPOS: u32 = 0x53AC;
const ID_INFO: u32 = 0x1549_A966;
const ID_TIMESCALE: u32 = 0x2A_D7B1;
const ID_DURATION: u32 = 0x4489;
const ID_TRACKS: u32 = 0x1654_AE6B;
const ID_TRACKENTRY: u32 = 0xAE;
const ID_TRACKNUMBER: u32 = 0xD7;
const ID_TRACKTYPE: u32 = 0x83;
const ID_CODECID: u32 = 0x86;
const ID_CODECPRIVATE: u32 = 0x63A2;
const ID_DEFAULTDURATION: u32 = 0x23_E383;
const ID_VIDEO: u32 = 0xE0;
const ID_PIXELWIDTH: u32 = 0xB0;
const ID_PIXELHEIGHT: u32 = 0xBA;
const ID_CUES: u32 = 0x1C53_BB6B;
const ID_CUEPOINT: u32 = 0xBB;
const ID_CUETIME: u32 = 0xB3;
const ID_CUETRACKPOS: u32 = 0xB7;
const ID_CUETRACK: u32 = 0xF7;
const ID_CUECLUSTERPOS: u32 = 0xF1;
const ID_CLUSTER: u32 = 0x1F43_B675;
const ID_TIMESTAMP: u32 = 0xE7;
const ID_SIMPLEBLOCK: u32 = 0xA3;
const ID_BLOCKGROUP: u32 = 0xA0;
const ID_BLOCK: u32 = 0xA1;
const ID_REFERENCEBLOCK: u32 = 0xFB;

/// Size of an element whose length was left open (a live recording's Segment or Cluster).
const UNKNOWN: u64 = u64::MAX;

/// Top-level elements of a Segment: one of these ends a Cluster of unknown size.
fn is_top(id: u32) -> bool {
    matches!(id, ID_CLUSTER | ID_CUES | ID_SEEKHEAD | ID_INFO | ID_TRACKS | 0x1254_C367 | 0x1941_A469 | 0x1043_A770 | ID_SEGMENT | ID_EBML)
}

/// An element's header at `at`: (id, payload start, payload size or UNKNOWN).
fn element(r: &mut Reader, at: u64) -> io::Result<Option<(u32, u64, u64)>> {
    let len = r.len();
    if at + 2 > len {
        return Ok(None);
    }
    let avail = (len - at).min(12) as usize;
    let b = r.bytes(at, avail)?;
    // (a header is twelve bytes at most: one that does not fit is cut by the end of the file)
    let cut = || io::Error::new(io::ErrorKind::UnexpectedEof, "the file ends inside an element");
    let idl = b[0].leading_zeros() as usize + 1;
    if idl > 4 {
        return Err(bad("not a Matroska element"));
    }
    if idl >= avail {
        return Err(cut());
    }
    let mut id = 0u32;
    for &x in &b[..idl] {
        id = id << 8 | x as u32;
    }
    let sl = b[idl].leading_zeros() as usize + 1;
    if sl > 8 {
        return Err(bad("a Matroska element with an impossible size"));
    }
    if idl + sl > avail {
        return Err(cut());
    }
    let mut size = (b[idl] as u64) & (0xff >> sl);
    let mut all_ones = size == (0xff >> sl) as u64;
    for &x in &b[idl + 1..idl + sl] {
        size = size << 8 | x as u64;
        all_ones &= x == 0xff;
    }
    Ok(Some((id, at + (idl + sl) as u64, if all_ones { UNKNOWN } else { size })))
}

/// An element's header inside a buffer: (id, payload start, payload size).
fn element_in(b: &[u8], at: usize) -> Option<(u32, usize, usize)> {
    let first = *b.get(at)?;
    let idl = first.leading_zeros() as usize + 1;
    if idl > 4 || at + idl >= b.len() {
        return None;
    }
    let mut id = 0u32;
    for &x in &b[at..at + idl] {
        id = id << 8 | x as u32;
    }
    let s0 = b[at + idl];
    let sl = s0.leading_zeros() as usize + 1;
    if sl > 8 || at + idl + sl > b.len() {
        return None;
    }
    let mut size = (s0 as u64) & (0xff >> sl);
    for &x in &b[at + idl + 1..at + idl + sl] {
        size = size << 8 | x as u64;
    }
    let start = at + idl + sl;
    let size = (size as usize).min(b.len() - start);
    Some((id, start, size))
}

/// The children of a master element held in memory.
fn children(b: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some((id, start, size)) = element_in(b, at) {
        out.push((id, &b[start..start + size]));
        at = start + size;
    }
    out
}

fn uint(b: &[u8]) -> u64 {
    b.iter().take(8).fold(0u64, |a, &x| a << 8 | x as u64)
}

fn float(b: &[u8]) -> f64 {
    match b.len() {
        4 => f32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f64,
        8 => f64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
        _ => 0.0,
    }
}

pub struct Mkv {
    r: Reader,
    track: Track,
    /// the video track's number in the blocks
    number: u64,
    /// seconds per timestamp unit
    scale: f64,
    /// where the Segment's payload ends
    seg_end: u64,
    first_cluster: u64,
    /// key frames: (time, position of the cluster)
    keys: Vec<(f64, u64)>,
    /// the key frames were found by reading through the file
    built: bool,
    // reading position: the next element, the cluster it is in (where it starts and ends, its time)
    at: u64,
    cluster_pos: u64,
    cluster_end: u64,
    cluster_time: f64,
    /// after a seek: frames before the key frame at this time are not handed out
    skip_until: Option<f64>,
    /// VP9 without a record: the codec string comes from the first key frame
    vp9_pending: bool,
}

impl Mkv {
    pub fn open(mut r: Reader, hints: Option<Hints>) -> io::Result<Mkv> {
        r.set_window(64 << 10);
        let (id, start, size) = element(&mut r, 0)?.ok_or_else(|| bad("an empty file"))?;
        if id != ID_EBML || size == UNKNOWN {
            return Err(bad("not a Matroska file"));
        }
        let (id, seg_start, seg_size) = element(&mut r, start + size)?.ok_or_else(|| bad("a Matroska file without a segment"))?;
        if id != ID_SEGMENT {
            return Err(bad("a Matroska file without a segment"));
        }
        let seg_end = if seg_size == UNKNOWN { r.len() } else { (seg_start + seg_size).min(r.len()) };
        // the elements before the first cluster: where things are, the time scale, the tracks
        let mut at = seg_start;
        let mut info: Option<Vec<u8>> = None;
        let mut tracks: Option<Vec<u8>> = None;
        let mut cues: Option<Vec<u8>> = None;
        let mut cues_at: Option<u64> = None;
        let mut first_cluster = None;
        while at < seg_end {
            let Some((id, start, size)) = element(&mut r, at)? else { break };
            if id == ID_CLUSTER {
                first_cluster = Some(at);
                break;
            }
            if size == UNKNOWN {
                return Err(bad("a Matroska element of unknown size before the first cluster"));
            }
            let read = |r: &mut Reader| -> io::Result<Vec<u8>> {
                if size > 256 << 20 {
                    return Err(bad("a Matroska header element is too large"));
                }
                Ok(r.bytes(start, size as usize)?.to_vec())
            };
            match id {
                ID_INFO => info = Some(read(&mut r)?),
                ID_TRACKS => tracks = Some(read(&mut r)?),
                ID_CUES => cues = Some(read(&mut r)?),
                ID_SEEKHEAD => {
                    let b = read(&mut r)?;
                    for (k, seek) in children(&b) {
                        if k != ID_SEEK {
                            continue;
                        }
                        let kids = children(seek);
                        let sid = kids.iter().find(|c| c.0 == ID_SEEKID).map(|c| uint(c.1) as u32);
                        let pos = kids.iter().find(|c| c.0 == ID_SEEKPOS).map(|c| uint(c.1));
                        if let (Some(ID_CUES), Some(p)) = (sid, pos) {
                            cues_at = Some(seg_start + p);
                        }
                    }
                }
                _ => {}
            }
            at = start + size;
        }
        let first_cluster = first_cluster.ok_or_else(|| bad("the recording has no frames"))?;
        let tracks = tracks.ok_or_else(|| bad("the recording has no track list"))?;
        let info = info.unwrap_or_default();
        let ik = children(&info);
        let unit_ns = ik.iter().find(|c| c.0 == ID_TIMESCALE).map(|c| uint(c.1)).filter(|&v| v > 0).unwrap_or(1_000_000);
        let scale = unit_ns as f64 / 1e9;
        let mut duration = ik.iter().find(|c| c.0 == ID_DURATION).map(|c| float(c.1) * scale).unwrap_or(0.0);
        // the first video track
        let mut found = None;
        for (id, entry) in children(&tracks) {
            if id != ID_TRACKENTRY {
                continue;
            }
            let k = children(entry);
            if k.iter().find(|c| c.0 == ID_TRACKTYPE).map(|c| uint(c.1)) == Some(1) {
                found = Some(k);
                break;
            }
        }
        let k = found.ok_or_else(|| bad("the recording has no video track"))?;
        let get = |id: u32| k.iter().find(|c| c.0 == id).map(|c| c.1);
        let number = get(ID_TRACKNUMBER).map(uint).ok_or_else(|| bad("the video track has no number"))?;
        let codec_id = get(ID_CODECID).map(|b| String::from_utf8_lossy(b).trim_end_matches('\0').to_string()).unwrap_or_default();
        let private = get(ID_CODECPRIVATE).unwrap_or(&[]);
        let video = get(ID_VIDEO).map(children).unwrap_or_default();
        let dim = |id: u32| video.iter().find(|c| c.0 == id).map(|c| uint(c.1) as u32).unwrap_or(0);
        let no = |what: &str| bad(format!("the {codec_id} track has no {what}"));
        let mut vp9_pending = false;
        let (codec_name, codec, description) = match codec_id.as_str() {
            "V_MPEG4/ISO/AVC" => ("h264", codec::avc(private).ok_or_else(|| no("usable codec record"))?, private.to_vec()),
            "V_MPEGH/ISO/HEVC" => ("hevc", codec::hevc(private, "hvc1").ok_or_else(|| no("usable codec record"))?, private.to_vec()),
            "V_AV1" => ("av1", codec::av1(private).unwrap_or_else(|| "av01.0.08M.08".to_string()), Vec::new()),
            "V_VP9" => {
                vp9_pending = true;
                ("vp9", "vp09.00.10.08".to_string(), Vec::new())
            }
            "V_VP8" => ("vp8", "vp8".to_string(), Vec::new()),
            other => return Err(bad(format!("video codec {other} is not supported (H.264, HEVC, AV1, VP9 and VP8 are)"))),
        };
        let frame_ns = get(ID_DEFAULTDURATION).map(uint).unwrap_or(0);
        let mut track = Track {
            container: "mkv".into(),
            codec_name: codec_name.into(),
            codec,
            description,
            width: dim(ID_PIXELWIDTH),
            height: dim(ID_PIXELHEIGHT),
            duration: 0.0,
            fps: if frame_ns > 0 { 1e9 / frame_ns as f64 } else { 0.0 },
            frames: 0,
        };
        // the key frames: the Cues (wherever they are), an index handed over, or a pass over the file
        if cues.is_none() {
            if let Some(p) = cues_at.filter(|p| *p < seg_end) {
                if let Ok(Some((ID_CUES, start, size))) = element(&mut r, p) {
                    if size != UNKNOWN && start + size <= r.len() && size <= 256 << 20 {
                        cues = Some(r.bytes(start, size as usize)?.to_vec());
                    }
                }
            }
        }
        let mut keys: Vec<(f64, u64)> = Vec::new();
        if let Some(c) = &cues {
            for (id, point) in children(c) {
                if id != ID_CUEPOINT {
                    continue;
                }
                let pk = children(point);
                let Some(time) = pk.iter().find(|c| c.0 == ID_CUETIME).map(|c| uint(c.1) as f64 * scale) else { continue };
                for (id, tp) in &pk {
                    if *id != ID_CUETRACKPOS {
                        continue;
                    }
                    let tk = children(tp);
                    let trk = tk.iter().find(|c| c.0 == ID_CUETRACK).map(|c| uint(c.1));
                    let pos = tk.iter().find(|c| c.0 == ID_CUECLUSTERPOS).map(|c| uint(c.1));
                    if let (Some(n), Some(p)) = (trk, pos) {
                        if n == number {
                            keys.push((time, seg_start + p));
                        }
                    }
                }
            }
            keys.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            keys.dedup_by(|a, b| a.0 == b.0);
        }
        let mut built = false;
        if keys.is_empty() || duration <= 0.0 {
            if let Some(h) = hints.filter(|h| !h.keys.is_empty()) {
                keys = h.keys;
                duration = h.duration;
            } else {
                let mut me = Mkv { r, track: track.clone(), number, scale, seg_end, first_cluster, keys: Vec::new(), built: false, at: first_cluster, cluster_pos: first_cluster, cluster_end: first_cluster, cluster_time: 0.0, skip_until: None, vp9_pending: false };
                let (k, d, n) = me.scan()?;
                r = me.r;
                // (the file's own cues are kept when it has them and only its length was missing)
                if keys.is_empty() {
                    keys = k;
                    built = true;
                }
                if duration <= 0.0 {
                    duration = d;
                    built = true;
                }
                track.frames = n;
            }
        }
        if keys.is_empty() {
            return Err(bad("the video has no key frame"));
        }
        track.duration = duration;
        if track.fps <= 0.0 && track.frames > 0 && duration > 0.0 {
            track.fps = track.frames as f64 / duration;
        }
        r.set_window(4 << 20);
        let mut me = Mkv { r, track, number, scale, seg_end, first_cluster, keys, built, at: first_cluster, cluster_pos: first_cluster, cluster_end: first_cluster, cluster_time: 0.0, skip_until: None, vp9_pending };
        if me.vp9_pending {
            // the first key frame says which VP9 profile this is
            me.seek(0.0)?;
            if let Some(s) = me.next()? {
                let head = me.r.bytes(s.offset, (s.size as usize).min(8))?.to_vec();
                me.track.codec = codec::vp9_from_frame(&head);
            }
            me.vp9_pending = false;
            me.at = me.first_cluster;
            me.cluster_end = me.first_cluster;
            me.skip_until = None;
        }
        Ok(me)
    }

    /// Read through every cluster: the key frames (time, cluster), the video's length and its
    /// frame count.
    fn scan(&mut self) -> io::Result<(Vec<(f64, u64)>, f64, u64)> {
        self.r.set_window(4 << 20);
        self.at = self.first_cluster;
        self.cluster_end = self.first_cluster;
        let mut keys: Vec<(f64, u64)> = Vec::new();
        let mut last = 0f64;
        let mut first = f64::INFINITY;
        let mut frames = 0u64;
        while let Some(s) = self.next_block()? {
            frames += 1;
            first = first.min(s.pts);
            last = last.max(s.pts);
            if s.key {
                keys.push((s.pts, self.cluster_pos));
            }
        }
        let per = if frames > 1 { (last - first) / (frames - 1) as f64 } else { 0.0 };
        keys.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        Ok((keys, if frames > 0 { last + per } else { 0.0 }, frames))
    }
}

impl Mkv {
    /// The next block of the video track from the reading position, entering clusters as they come.
    /// A recording cut off inside an element, or damaged from some point on (the tail a power cut
    /// left filled with zeros), ends there: what came before is the video. Only a failure to read
    /// the file itself is an error.
    fn next_block(&mut self) -> io::Result<Option<Sample>> {
        match self.next_block_or_damage() {
            Err(e) if matches!(e.kind(), io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData) => {
                // (and stays ended: the position is past everything)
                self.at = self.seg_end;
                Ok(None)
            }
            other => other,
        }
    }

    fn next_block_or_damage(&mut self) -> io::Result<Option<Sample>> {
        loop {
            if self.at >= self.seg_end {
                return Ok(None);
            }
            let Some(el) = element(&mut self.r, self.at)? else { return Ok(None) };
            let (id, start, size) = el;
            if self.at >= self.cluster_end || is_top(id) {
                // between clusters
                if id == ID_CLUSTER {
                    self.cluster_pos = self.at;
                    self.cluster_end = if size == UNKNOWN { self.seg_end } else { (start + size).min(self.seg_end) };
                    self.cluster_time = 0.0;
                    self.at = start;
                    continue;
                }
                if size == UNKNOWN {
                    return Ok(None);
                }
                self.cluster_end = self.at;
                self.at = start + size;
                continue;
            }
            if size == UNKNOWN || start + size > self.seg_end {
                return Ok(None);
            }
            let next = start + size;
            match id {
                ID_TIMESTAMP => {
                    let n = size.min(8) as usize;
                    self.cluster_time = uint(self.r.bytes(start, n)?) as f64 * self.scale;
                }
                ID_SIMPLEBLOCK => {
                    if let Some((s, flags)) = self.block(start, size)? {
                        self.at = next;
                        return Ok(Some(Sample { key: flags & 0x80 != 0, ..s }));
                    }
                }
                ID_BLOCKGROUP => {
                    // a Block and, for a frame that needs others, a ReferenceBlock
                    let mut at = start;
                    let mut found = None;
                    let mut refs = false;
                    while at < next {
                        let Some((cid, cs, csize)) = element(&mut self.r, at)? else { break };
                        if csize == UNKNOWN || cs + csize > next {
                            break;
                        }
                        match cid {
                            ID_BLOCK => found = self.block(cs, csize)?,
                            ID_REFERENCEBLOCK => refs = true,
                            _ => {}
                        }
                        at = cs + csize;
                    }
                    if let Some((s, _)) = found {
                        self.at = next;
                        return Ok(Some(Sample { key: !refs, ..s }));
                    }
                }
                _ => {}
            }
            self.at = next;
        }
    }

    /// A block's frame when it is the video track's: (frame, the block's flags).
    fn block(&mut self, start: u64, size: u64) -> io::Result<Option<(Sample, u8)>> {
        if size < 4 {
            return Ok(None);
        }
        if size > MAX_BLOCK {
            return Err(bad("a frame of impossible size"));
        }
        let h = self.r.bytes(start, size.min(12) as usize)?;
        let nl = h[0].leading_zeros() as usize + 1;
        if nl > 8 || nl + 3 > h.len() {
            return Ok(None);
        }
        let mut number = (h[0] as u64) & (0xff >> nl);
        for &x in &h[1..nl] {
            number = number << 8 | x as u64;
        }
        if number != self.number {
            return Ok(None);
        }
        let rel = i16::from_be_bytes([h[nl], h[nl + 1]]) as f64;
        let flags = h[nl + 2];
        // (video frames are not laced)
        if flags & 0x06 != 0 {
            return Ok(None);
        }
        let head = (nl + 3) as u64;
        Ok(Some((Sample { pts: self.cluster_time + rel * self.scale, key: false, offset: start + head, size: (size - head) as u32 }, flags)))
    }
}

impl Demuxer for Mkv {
    fn track(&self) -> &Track {
        &self.track
    }

    fn seek(&mut self, t: f64) -> io::Result<f64> {
        let k = last_at_or_before(&self.keys, t);
        let (kt, pos) = self.keys.get(k).copied().ok_or_else(|| bad("the video has no key frame"))?;
        self.at = pos;
        self.cluster_end = pos;
        self.skip_until = Some(kt);
        Ok(kt)
    }

    fn next(&mut self) -> io::Result<Option<Sample>> {
        loop {
            let Some(s) = self.next_block()? else { return Ok(None) };
            if let Some(k) = self.skip_until {
                // the cluster may begin before its key frame: start at that key frame
                if !(s.key && s.pts >= k - 1e-4) {
                    continue;
                }
                self.skip_until = None;
            }
            return Ok(Some(s));
        }
    }

    fn data(&mut self, s: &Sample) -> io::Result<&[u8]> {
        self.r.bytes(s.offset, s.size as usize)
    }

    fn key_before(&mut self, t: f64) -> Option<f64> {
        self.keys.get(last_at_or_before(&self.keys, t)).map(|k| k.0)
    }

    fn hints(&self) -> Option<Hints> {
        self.built.then(|| Hints { keys: self.keys.clone(), duration: self.track.duration })
    }

    fn reads(&self) -> u64 {
        self.r.reads
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(id: u32, payload: &[u8]) -> Vec<u8> {
        let idb = id.to_be_bytes();
        let skip = idb.iter().position(|b| *b != 0).unwrap_or(3);
        let mut v = idb[skip..].to_vec();
        // sizes as 4-byte numbers (any width is allowed)
        v.extend_from_slice(&(0x1000_0000u32 | payload.len() as u32).to_be_bytes());
        v.extend_from_slice(payload);
        v
    }

    fn el_open(id: u32, payload: &[u8]) -> Vec<u8> {
        let idb = id.to_be_bytes();
        let skip = idb.iter().position(|b| *b != 0).unwrap_or(3);
        let mut v = idb[skip..].to_vec();
        v.push(0xff);
        v.extend_from_slice(payload);
        v
    }

    fn simple(track: u8, rel: i16, key: bool, data: &[u8]) -> Vec<u8> {
        let mut p = vec![0x80 | track];
        p.extend_from_slice(&rel.to_be_bytes());
        p.push(if key { 0x80 } else { 0 });
        p.extend_from_slice(data);
        el(ID_SIMPLEBLOCK, &p)
    }

    fn tracks() -> Vec<u8> {
        let video = el(ID_VIDEO, &[el(ID_PIXELWIDTH, &[0x07, 0x80]), el(ID_PIXELHEIGHT, &[0x04, 0x38])].concat());
        let audio = el(ID_TRACKENTRY, &[el(ID_TRACKNUMBER, &[1]), el(ID_TRACKTYPE, &[2]), el(ID_CODECID, b"A_OPUS")].concat());
        let entry = el(ID_TRACKENTRY, &[el(ID_TRACKNUMBER, &[2]), el(ID_TRACKTYPE, &[1]), el(ID_CODECID, b"V_AV1"), el(ID_CODECPRIVATE, &[0x81, 0x08, 0x0c, 0x00]), video].concat());
        el(ID_TRACKS, &[audio, entry].concat())
    }

    fn header() -> Vec<u8> {
        [el(ID_INFO, &el(ID_TIMESCALE, &[0x0f, 0x42, 0x40])), tracks()].concat()
    }

    fn cluster1() -> Vec<u8> {
        [el(ID_TIMESTAMP, &[0]), simple(2, 0, true, b"k0"), simple(1, 3, true, b"audio"), simple(2, 33, false, b"p1"), simple(2, 67, false, b"p2")].concat()
    }

    fn cluster2() -> Vec<u8> {
        let group = el(ID_BLOCKGROUP, &[el(ID_BLOCK, &[0x82, 0, 0, 0, b'p', b'3']), el(ID_REFERENCEBLOCK, &[0xdf])].concat());
        [el(ID_TIMESTAMP, &[100]), group, simple(2, 33, true, b"k4"), simple(2, 66, false, b"p5")].concat()
    }

    /// Two clusters of a video track (number 2) and an audio track (1); the second cluster starts
    /// with a frame that is no key frame.
    fn clusters(open: bool) -> Vec<u8> {
        if open {
            [el_open(ID_CLUSTER, &cluster1()), el_open(ID_CLUSTER, &cluster2())].concat()
        } else {
            [el(ID_CLUSTER, &cluster1()), el(ID_CLUSTER, &cluster2())].concat()
        }
    }

    fn file(open: bool) -> Vec<u8> {
        let seg = [header(), clusters(open)].concat();
        let mut f = el(ID_EBML, &[0x42, 0x82, 0x84, b'w', b'e', b'b', b'm']);
        f.extend(if open { el_open(ID_SEGMENT, &seg) } else { el(ID_SEGMENT, &seg) });
        f
    }

    fn frames(d: &mut Mkv) -> Vec<(i32, bool, String)> {
        let mut got = Vec::new();
        while let Some(s) = d.next().unwrap() {
            let b = d.data(&s).unwrap().to_vec();
            got.push(((s.pts * 1000.0).round() as i32, s.key, String::from_utf8(b).unwrap()));
        }
        got
    }

    #[test]
    fn frames_of_a_file_without_cues() {
        for open in [false, true] {
            let mut d = Mkv::open(Reader::new(Box::new(file(open))), None).unwrap();
            let t = d.track().clone();
            assert_eq!((t.codec.as_str(), t.width, t.height, t.frames), ("av01.0.08M.08", 1920, 1080, 6));
            assert!((t.duration - 0.1992).abs() < 1e-3, "{}", t.duration);
            let all = vec![(0, true, "k0".to_string()), (33, false, "p1".into()), (67, false, "p2".into()), (100, false, "p3".into()), (133, true, "k4".into()), (166, false, "p5".into())];
            assert_eq!(frames(&mut d), all);
            // the index was made by reading through: it can be handed on
            let h = d.hints().unwrap();
            assert_eq!(h.keys.len(), 2);
            assert!((h.keys[1].0 - 0.133).abs() < 1e-9);
            // a seek into the second cluster starts at its key frame, not at the frame before it
            assert!((d.seek(0.15).unwrap() - 0.133).abs() < 1e-9);
            assert_eq!(frames(&mut d), all[4..].to_vec());
            assert!((d.seek(0.12).unwrap() - 0.0).abs() < 1e-9);
            assert_eq!(frames(&mut d), all);
            // another worker opens the file with the index
            let mut d2 = Mkv::open(Reader::new(Box::new(file(open))), Some(h)).unwrap();
            assert!(d2.hints().is_none());
            d2.seek(0.14).unwrap();
            assert_eq!(frames(&mut d2), all[4..].to_vec());
        }
    }

    #[test]
    fn a_file_with_cues_is_not_read_through() {
        let info = el(ID_INFO, &[el(ID_TIMESCALE, &[0x0f, 0x42, 0x40]), el(ID_DURATION, &200f32.to_be_bytes())].concat());
        let (c1, c2) = (el(ID_CLUSTER, &cluster1()), el(ID_CLUSTER, &cluster2()));
        let cue = |time: u8, pos: u32| el(ID_CUEPOINT, &[el(ID_CUETIME, &[time]), el(ID_CUETRACKPOS, &[el(ID_CUETRACK, &[2]), el(ID_CUECLUSTERPOS, &pos.to_be_bytes())].concat())].concat());
        // positions count from the Segment's payload: the clusters follow the info, the tracks and
        // the cues themselves
        let cues_len = el(ID_CUES, &[cue(0, 0), cue(133, 0)].concat()).len();
        let base = (info.len() + tracks().len() + cues_len) as u32;
        let cues = el(ID_CUES, &[cue(0, base), cue(133, base + c1.len() as u32)].concat());
        let seg = [info, tracks(), cues, c1, c2].concat();
        let mut f = el(ID_EBML, &[0x42, 0x82, 0x84, b'w', b'e', b'b', b'm']);
        f.extend(el(ID_SEGMENT, &seg));
        let mut d = Mkv::open(Reader::new(Box::new(f)), None).unwrap();
        assert!(d.hints().is_none());
        assert!((d.track().duration - 0.2).abs() < 1e-9);
        assert!((d.seek(0.19).unwrap() - 0.133).abs() < 1e-9);
        let got = frames(&mut d);
        assert_eq!(got.iter().map(|g| g.2.as_str()).collect::<Vec<_>>(), vec!["k4", "p5"]);
        assert_eq!(d.key_before(0.1), Some(0.0));
        d.seek(0.0).unwrap();
        assert_eq!(frames(&mut d).len(), 6);
    }

    /// A recording that stopped inside its last element, or whose end a power cut left filled with
    /// zeros, is the frames before that: it used to be refused whole when the cut fell inside an
    /// element's header, or when what followed was no element.
    #[test]
    fn a_recording_cut_off_or_damaged_at_its_end_ends_there() {
        let whole = file(true);
        let read = |f: Vec<u8>| frames(&mut Mkv::open(Reader::new(Box::new(f)), None).unwrap());
        let all = read(whole.clone());
        assert_eq!(all.len(), 6);
        // the last frame's element is 11 bytes (1 of id, 4 of size, 6 of block): cut inside the
        // block, inside the size, and after the id's only byte
        for cut in [3, 8, 10] {
            assert_eq!(read(whole[..whole.len() - cut].to_vec()), all[..5].to_vec(), "cut {cut} bytes before the end");
        }
        // zeros after the last whole frame
        assert_eq!(read([&whole[..], &[0u8; 64][..]].concat()), all);
        // (zeros where a cut frame's last bytes were complete that frame, with zeros for its end:
        // the decoder is the one to refuse it)
        let filled = read([&whole[..whole.len() - 3], &[0u8; 64][..]].concat());
        assert_eq!(filled.len(), 6);
        assert_eq!(filled[..5], all[..5]);
        // a seek after the damaged end still finds the frames before it
        let mut d = Mkv::open(Reader::new(Box::new([&whole[..], &[0u8; 64][..]].concat())), None).unwrap();
        assert_eq!(frames(&mut d).len(), 6);
        d.seek(0.15).unwrap();
        assert_eq!(frames(&mut d), all[4..].to_vec());
    }
}
