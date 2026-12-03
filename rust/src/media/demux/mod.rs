//! Recordings taken apart without ffmpeg: the video track of an MP4 / MOV file (plain or
//! fragmented) or a Matroska / WebM file as coded frames in decoding order, with their times and
//! key-frame marks, and what a decoder needs to be set up for them. The browser's review page
//! decodes them with WebCodecs (the codec string and description are WebCodecs'); natively the
//! same code is checked against `ffprobe -show_packets` (`examples/demux_check.rs`).
//!
//! Bytes come through `Bytes` (a file natively, `File.slice` in a Web Worker), read in large
//! blocks: a recording is gigabytes and is never loaded whole.

use std::io;

use serde::{Deserialize, Serialize};

pub mod codec;
pub mod mkv;
pub mod mp4;

/// Random access to the recording's bytes.
pub trait Bytes {
    fn len(&self) -> u64;
    /// Fill `buf` from `offset` (an error when the file ends before it is full).
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
}

#[cfg(not(target_arch = "wasm32"))]
impl Bytes for std::fs::File {
    fn len(&self) -> u64 {
        self.metadata().map(|m| m.len()).unwrap_or(0)
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        use std::io::{Read, Seek, SeekFrom};
        self.seek(SeekFrom::Start(offset))?;
        self.read_exact(buf)
    }
}

/// A recording held in memory (tests).
impl Bytes for Vec<u8> {
    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let a = offset as usize;
        let b = a.checked_add(buf.len()).filter(|b| *b <= <[u8]>::len(self)).ok_or_else(|| bad("read past the end"))?;
        buf.copy_from_slice(&self[a..b]);
        Ok(())
    }
}

/// Larger than any index block or frame of a recording: a size past it is a damaged file's (and
/// would be asked of the memory at once).
pub(crate) const MAX_BLOCK: u64 = 256 << 20;

pub(crate) fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// The bytes with a window of read-ahead: parsing asks for a few bytes at a time, frames are read
/// one after the other.
pub struct Reader {
    src: Box<dyn Bytes>,
    len: u64,
    buf: Vec<u8>,
    at: u64,
    window: usize,
    /// how often the source was asked (a measure of how well the window fits)
    pub reads: u64,
}

impl Reader {
    pub fn new(src: Box<dyn Bytes>) -> Reader {
        let len = src.len();
        Reader { src, len, buf: Vec::new(), at: 0, window: 256 << 10, reads: 0 }
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Bytes read ahead at a time (parsing an index: small; frames: a few megabytes).
    pub fn set_window(&mut self, n: usize) {
        self.window = n.max(4 << 10);
    }

    /// `n` bytes at `offset` (valid until the next call).
    pub fn bytes(&mut self, offset: u64, n: usize) -> io::Result<&[u8]> {
        let end = offset.checked_add(n as u64).ok_or_else(|| bad("offset overflow"))?;
        if end > self.len {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file ends inside an element"));
        }
        if offset < self.at || end > self.at + self.buf.len() as u64 {
            let want = (n.max(self.window) as u64).min(self.len - offset) as usize;
            // (a large block read once, the file's index, does not stay allocated behind the frames)
            if self.buf.capacity() > want.saturating_mul(4).max(8 << 20) {
                self.buf = Vec::new();
            }
            // (nothing of the old window is handed out after a read that failed)
            self.buf.clear();
            self.buf.try_reserve_exact(want).map_err(|_| bad("not enough memory to read a block of the file"))?;
            self.buf.resize(want, 0);
            if let Err(e) = self.src.read_at(offset, &mut self.buf) {
                self.buf.clear();
                return Err(e);
            }
            self.at = offset;
            self.reads += 1;
        }
        let a = (offset - self.at) as usize;
        Ok(&self.buf[a..a + n])
    }

    pub fn u32(&mut self, o: u64) -> io::Result<u32> {
        let b = self.bytes(o, 4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u64(&mut self, o: u64) -> io::Result<u64> {
        let b = self.bytes(o, 8)?;
        Ok(u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }
}

/// The video track and what a decoder is configured with.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Track {
    /// "mp4" or "mkv"
    pub container: String,
    /// "h264", "hevc", "av1", "vp9" or "vp8"
    pub codec_name: String,
    /// the WebCodecs codec string ("avc1.640028", "av01.0.08M.08", "vp09.00.40.08", ...)
    pub codec: String,
    /// the decoder's description (avcC / hvcC record) when the codec needs one
    #[serde(skip)]
    pub description: Vec<u8>,
    /// coded size
    pub width: u32,
    pub height: u32,
    /// seconds from the first frame to the end of the last
    pub duration: f64,
    /// frames a second (from the track's frame count or frame duration; 0: unknown)
    pub fps: f64,
    /// frames in the track when the container says (0: unknown)
    pub frames: u64,
}

/// One coded frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    /// presentation time, seconds
    pub pts: f64,
    /// a key frame: decoding can start here
    pub key: bool,
    pub offset: u64,
    pub size: u32,
}

/// Where decoding can start: a key frame's time and where its container unit begins. Made once
/// when a file has no index of its own (a recording cut off, a fragmented file, a live WebM) and
/// handed to the other workers, so only one of them reads through the file for it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Hints {
    /// (key frame time in seconds, byte position of its cluster / fragment)
    pub keys: Vec<(f64, u64)>,
    /// seconds of video (when the header does not say)
    pub duration: f64,
}

/// A recording's video track as coded frames in decoding order.
pub trait Demuxer {
    fn track(&self) -> &Track;
    /// Continue at the last key frame at or before `t` (the first one when there is none before);
    /// returns its time.
    fn seek(&mut self, t: f64) -> io::Result<f64>;
    /// The next frame in decoding order, or None at the end.
    fn next(&mut self) -> io::Result<Option<Sample>>;
    /// A frame's bytes (valid until the next call).
    fn data(&mut self, s: &Sample) -> io::Result<&[u8]>;
    /// The time of the last key frame at or before `t` (None: no index to tell without reading on).
    fn key_before(&mut self, t: f64) -> Option<f64>;
    /// The index this demuxer had to build by reading through the file (None: the file has one).
    fn hints(&self) -> Option<Hints>;
    /// Reads of the source so far.
    fn reads(&self) -> u64;
}

/// Open a recording: MP4 / MOV (`ftyp`, `moov`...) or Matroska / WebM (EBML). `hints`: the index
/// another worker already built for this file.
pub fn open(src: Box<dyn Bytes>, hints: Option<Hints>) -> io::Result<Box<dyn Demuxer>> {
    let mut r = Reader::new(src);
    if r.len() < 16 {
        return Err(bad("the file is too short to be a video"));
    }
    let head = r.bytes(0, 12)?.to_vec();
    if head[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Ok(Box::new(mkv::Mkv::open(r, hints)?));
    }
    let kind = &head[4..8];
    if [b"ftyp", b"moov", b"mdat", b"free", b"skip", b"wide", b"styp", b"moof"].iter().any(|k| kind == &k[..]) {
        return Ok(Box::new(mp4::Mp4::open(r, hints)?));
    }
    Err(bad("not an MP4, MOV, MKV or WebM file"))
}

/// The index of the last entry of `keys` (sorted by time) at or before `t`; 0 when all are later.
pub(crate) fn last_at_or_before(keys: &[(f64, u64)], t: f64) -> usize {
    let n = keys.partition_point(|k| k.0 <= t + 1e-6);
    n.saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reader_windows_reads() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let mut r = Reader::new(Box::new(data.clone()));
        r.set_window(4096);
        assert_eq!(r.u32(0).unwrap(), u32::from_be_bytes([0, 1, 2, 3]));
        assert_eq!(r.bytes(10, 5).unwrap(), &data[10..15]);
        assert_eq!(r.reads, 1);
        // past the window: a new read; back before it: another
        assert_eq!(r.bytes(50_000, 3).unwrap(), &data[50_000..50_003]);
        assert_eq!(r.bytes(4, 2).unwrap(), &data[4..6]);
        assert_eq!(r.reads, 3);
        // a request larger than the window is read whole
        assert_eq!(r.bytes(60_000, 20_000).unwrap(), &data[60_000..80_000]);
        assert!(r.bytes(99_999, 2).is_err());
    }

    #[test]
    fn keys_by_time() {
        let k = vec![(0.0, 10), (2.0, 20), (4.0, 30)];
        assert_eq!(last_at_or_before(&k, -1.0), 0);
        assert_eq!(last_at_or_before(&k, 0.0), 0);
        assert_eq!(last_at_or_before(&k, 3.9), 1);
        assert_eq!(last_at_or_before(&k, 4.0), 2);
        assert_eq!(last_at_or_before(&k, 99.0), 2);
        assert_eq!(last_at_or_before(&[], 1.0), 0);
    }

    #[test]
    fn unknown_files_are_refused() {
        assert!(open(Box::new(vec![0u8; 64]), None).is_err());
        assert!(open(Box::new(b"RIFF....AVI LIST".to_vec()), None).is_err());
    }
}
