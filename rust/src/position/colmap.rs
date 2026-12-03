//! COLMAP's binary model files (cameras.bin, images.bin, points3D.bin): reading the reconstruction a
//! stage model is built from (tools/stage3d/sfm.py), and writing a reduced copy for other tools (the
//! Gaussian-splatting dataset of `s3 survey splat`).

use std::io::Write;
use std::path::Path;

use anyhow::{bail, Context, Result};

#[derive(Clone, Debug)]
pub struct Camera {
    pub id: u32,
    /// COLMAP camera model id (0 = SIMPLE_PINHOLE, 1 = PINHOLE, ...)
    pub model: i32,
    pub width: u64,
    pub height: u64,
    pub params: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub id: u32,
    /// rotation world -> camera as a quaternion (w, x, y, z), and translation
    pub q: [f64; 4],
    pub t: [f64; 3],
    pub camera: u32,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Point {
    pub id: u64,
    pub xyz: [f64; 3],
    pub rgb: [u8; 3],
    pub error: f64,
    /// (image id, keypoint index) of every observation
    pub track: Vec<(u32, u32)>,
}

fn params_of(model: i32) -> Result<usize> {
    Ok(match model {
        0 => 3,  // SIMPLE_PINHOLE
        1 => 4,  // PINHOLE
        2 => 4,  // SIMPLE_RADIAL
        3 => 5,  // RADIAL
        4 => 8,  // OPENCV
        5 => 8,  // OPENCV_FISHEYE
        6 => 12, // FULL_OPENCV
        _ => bail!("COLMAP camera model {model} not handled"),
    })
}

struct R<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.at + n > self.b.len() {
            bail!("COLMAP file truncated");
        }
        let s = &self.b[self.at..self.at + n];
        self.at += n;
        Ok(s)
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
}

pub fn read_cameras(path: &Path) -> Result<Vec<Camera>> {
    let b = std::fs::read(path).with_context(|| path.display().to_string())?;
    let mut r = R { b: &b, at: 0 };
    let n = r.u64()?;
    let mut out = Vec::new();
    for _ in 0..n {
        let id = r.i32()? as u32;
        let model = r.i32()?;
        let width = r.u64()?;
        let height = r.u64()?;
        let params = (0..params_of(model)?).map(|_| r.f64()).collect::<Result<_>>()?;
        out.push(Camera { id, model, width, height, params });
    }
    Ok(out)
}

/// Images without their keypoints (those are only skipped).
pub fn read_images(path: &Path) -> Result<Vec<Image>> {
    let b = std::fs::read(path).with_context(|| path.display().to_string())?;
    let mut r = R { b: &b, at: 0 };
    let n = r.u64()?;
    let mut out = Vec::new();
    for _ in 0..n {
        let id = r.u32()?;
        let q = [r.f64()?, r.f64()?, r.f64()?, r.f64()?];
        let t = [r.f64()?, r.f64()?, r.f64()?];
        let camera = r.u32()?;
        let mut name = Vec::new();
        loop {
            let c = r.take(1)?[0];
            if c == 0 {
                break;
            }
            name.push(c);
        }
        let np = r.u64()? as usize;
        r.take(np * 24)?;
        out.push(Image { id, q, t, camera, name: String::from_utf8_lossy(&name).into_owned() });
    }
    Ok(out)
}

pub fn read_points(path: &Path) -> Result<Vec<Point>> {
    let b = std::fs::read(path).with_context(|| path.display().to_string())?;
    let mut r = R { b: &b, at: 0 };
    let n = r.u64()?;
    let mut out = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let id = r.u64()?;
        let xyz = [r.f64()?, r.f64()?, r.f64()?];
        let c = r.take(3)?;
        let rgb = [c[0], c[1], c[2]];
        let error = r.f64()?;
        let tl = r.u64()? as usize;
        let mut track = Vec::with_capacity(tl);
        for _ in 0..tl {
            track.push((r.u32()?, r.u32()?));
        }
        out.push(Point { id, xyz, rgb, error, track });
    }
    Ok(out)
}

pub fn write_cameras(path: &Path, cams: &[Camera]) -> Result<()> {
    let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
    w.write_all(&(cams.len() as u64).to_le_bytes())?;
    for c in cams {
        w.write_all(&(c.id as i32).to_le_bytes())?;
        w.write_all(&c.model.to_le_bytes())?;
        w.write_all(&c.width.to_le_bytes())?;
        w.write_all(&c.height.to_le_bytes())?;
        for p in &c.params {
            w.write_all(&p.to_le_bytes())?;
        }
    }
    Ok(())
}

/// Images with no keypoints.
pub fn write_images(path: &Path, imgs: &[Image]) -> Result<()> {
    let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
    w.write_all(&(imgs.len() as u64).to_le_bytes())?;
    for i in imgs {
        w.write_all(&i.id.to_le_bytes())?;
        for v in i.q.iter().chain(i.t.iter()) {
            w.write_all(&v.to_le_bytes())?;
        }
        w.write_all(&i.camera.to_le_bytes())?;
        w.write_all(i.name.as_bytes())?;
        w.write_all(&[0u8])?;
        w.write_all(&0u64.to_le_bytes())?;
    }
    Ok(())
}

/// Points with their tracks left out (an initialisation only needs position and colour).
pub fn write_points(path: &Path, pts: &[Point]) -> Result<()> {
    let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
    w.write_all(&(pts.len() as u64).to_le_bytes())?;
    for p in pts {
        w.write_all(&p.id.to_le_bytes())?;
        for v in &p.xyz {
            w.write_all(&v.to_le_bytes())?;
        }
        w.write_all(&p.rgb)?;
        w.write_all(&p.error.to_le_bytes())?;
        w.write_all(&0u64.to_le_bytes())?;
    }
    Ok(())
}

/// Quaternion (w, x, y, z) of a rotation matrix.
pub fn quat_of(m: &[[f64; 3]; 3]) -> [f64; 4] {
    let tr = m[0][0] + m[1][1] + m[2][2];
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [0.25 * s, (m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, 0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][2] - m[2][0]) / s, (m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[1][0] - m[0][1]) / s, (m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s]
    };
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    let q = q.map(|v| v / n);
    if q[0] < 0.0 { q.map(|v| -v) } else { q }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_written_read_back() {
        let dir = std::env::temp_dir().join(format!("s3_colmap_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cams = vec![Camera { id: 1, model: 0, width: 1280, height: 720, params: vec![691.0, 640.0, 360.0] }];
        let imgs = vec![Image { id: 7, q: [1.0, 0.0, 0.0, 0.0], t: [0.5, -1.0, 2.0], camera: 1, name: "a_b01_0001.0.jpg".into() }];
        let pts = vec![Point { id: 3, xyz: [1.0, 2.0, 3.0], rgb: [10, 20, 30], error: 0.5, track: vec![] }];
        write_cameras(&dir.join("cameras.bin"), &cams).unwrap();
        write_images(&dir.join("images.bin"), &imgs).unwrap();
        write_points(&dir.join("points3D.bin"), &pts).unwrap();
        let c = read_cameras(&dir.join("cameras.bin")).unwrap();
        let i = read_images(&dir.join("images.bin")).unwrap();
        let p = read_points(&dir.join("points3D.bin")).unwrap();
        assert_eq!((c[0].width, c[0].params.len()), (1280, 3));
        assert_eq!((i[0].id, i[0].name.as_str(), i[0].t), (7, "a_b01_0001.0.jpg", [0.5, -1.0, 2.0]));
        assert_eq!((p[0].id, p[0].rgb), (3, [10, 20, 30]));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn quaternion_of_a_rotation() {
        // 90 degrees about z
        let m = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let q = quat_of(&m);
        let h = std::f64::consts::FRAC_1_SQRT_2;
        assert!((q[0] - h).abs() < 1e-12 && q[1].abs() < 1e-12 && q[2].abs() < 1e-12 && (q[3] - h).abs() < 1e-12, "{q:?}");
    }
}
