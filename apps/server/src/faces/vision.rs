//! Picture work for the face models ([`super::engine`]), apart from ONNX
//! Runtime so it is tested without it: YuNet's input and the faces in its
//! output, and a face cut out and lined up for SFace.

use image::RgbImage;

/// A face YuNet found, in the pixels of the picture it looked at: its box
/// (left, top, right, bottom), its five landmarks (eyes, nose tip, mouth
/// corners) and how sure it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub bbox: [f32; 4],
    pub score: f32,
    pub landmarks: [[f32; 2]; 5],
}

impl Found {
    pub fn height(&self) -> f32 {
        self.bbox[3] - self.bbox[1]
    }

    pub fn area(&self) -> f32 {
        (self.bbox[2] - self.bbox[0]).max(0.0) * self.height().max(0.0)
    }
}

/// YuNet's three outputs per picture: one cell every 8, 16 and 32 pixels.
pub const STRIDES: [usize; 3] = [8, 16, 32];

/// Faces overlapping a surer one by more than this are the same face.
const SAME_FACE: f32 = 0.3;

/// The picture as YuNet takes it: BGR, 0-255, one plane per color, padded
/// right and down to a multiple of 32. Returns the data, its height and its
/// width.
pub fn yunet_input(img: &RgbImage) -> (Vec<f32>, usize, usize) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let (pw, ph) = (w.div_ceil(32) * 32, h.div_ceil(32) * 32);
    let plane = pw * ph;
    let mut data = vec![0.0; 3 * plane];
    for (x, y, p) in img.enumerate_pixels() {
        let i = y as usize * pw + x as usize;
        data[i] = f32::from(p[2]);
        data[plane + i] = f32::from(p[1]);
        data[2 * plane + i] = f32::from(p[0]);
    }
    (data, ph, pw)
}

/// One stride's outputs: per cell a class and an object score, a box (4
/// numbers) and the landmarks (10).
#[derive(Clone, Copy)]
pub struct StrideOut<'a> {
    pub cls: &'a [f32],
    pub obj: &'a [f32],
    pub bbox: &'a [f32],
    pub kps: &'a [f32],
}

/// The faces in YuNet's outputs for an input `padded_width` wide (as
/// [`yunet_input`] made it), scored at least `threshold`, surest first, each
/// face once.
pub fn yunet_faces(outputs: &[StrideOut<'_>; 3], padded_width: usize, threshold: f32) -> Vec<Found> {
    let mut found = Vec::new();
    for (out, stride) in outputs.iter().zip(STRIDES) {
        let cols = padded_width / stride;
        let s = stride as f32;
        let cells = out.cls.len().min(out.obj.len()).min(out.bbox.len() / 4).min(out.kps.len() / 10);
        for i in 0..cells {
            let score = (out.cls[i].clamp(0.0, 1.0) * out.obj[i].clamp(0.0, 1.0)).sqrt();
            if score < threshold {
                continue;
            }
            let (row, col) = ((i / cols) as f32, (i % cols) as f32);
            let b = &out.bbox[i * 4..i * 4 + 4];
            let (cx, cy) = ((col + b[0]) * s, (row + b[1]) * s);
            let (w, h) = (b[2].exp() * s, b[3].exp() * s);
            let k = &out.kps[i * 10..i * 10 + 10];
            let landmarks = std::array::from_fn(|n| [(col + k[2 * n]) * s, (row + k[2 * n + 1]) * s]);
            found.push(Found { bbox: [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0], score, landmarks });
        }
    }
    distinct(found)
}

/// How much two boxes overlap: their intersection over their union.
pub fn overlap(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let w = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let h = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let inter = w * h;
    let union = (a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter;
    if union > 0.0 { inter / union } else { 0.0 }
}

/// Each face once: of boxes that overlap, the surest.
fn distinct(mut found: Vec<Found>) -> Vec<Found> {
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Found> = Vec::new();
    for f in found {
        if kept.iter().all(|k| overlap(&k.bbox, &f.bbox) <= SAME_FACE) {
            kept.push(f);
        }
    }
    kept
}

/// Where SFace (like ArcFace) expects the five landmarks in its 112-pixel
/// square.
pub const ALIGNED: [[f32; 2]; 5] =
    [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]];
pub const ALIGNED_SIZE: usize = 112;

/// The scale, turn and shift that best take `from` onto `to` (least
/// squares), as `[a, b, tx, ty]`: x' = a·x − b·y + tx, y' = b·x + a·y + ty.
pub fn similarity(from: &[[f32; 2]; 5], to: &[[f32; 2]; 5]) -> [f32; 4] {
    let mean = |p: &[[f32; 2]; 5]| {
        let (x, y) = p.iter().fold((0.0, 0.0), |(x, y), q| (x + q[0], y + q[1]));
        [x / 5.0, y / 5.0]
    };
    let (fm, tm) = (mean(from), mean(to));
    let (mut num_a, mut num_b, mut den) = (0.0, 0.0, 0.0);
    for (p, q) in from.iter().zip(to) {
        let (px, py) = (p[0] - fm[0], p[1] - fm[1]);
        let (qx, qy) = (q[0] - tm[0], q[1] - tm[1]);
        num_a += px * qx + py * qy;
        num_b += px * qy - py * qx;
        den += px * px + py * py;
    }
    if den <= f32::EPSILON {
        return [1.0, 0.0, tm[0] - fm[0], tm[1] - fm[1]];
    }
    let (a, b) = (num_a / den, num_b / den);
    [a, b, tm[0] - (a * fm[0] - b * fm[1]), tm[1] - (b * fm[0] + a * fm[1])]
}

/// The face with these landmarks cut out of `img` and lined up as SFace
/// takes it: 112 × 112, RGB, 0-255, one plane per color. Outside the
/// picture is black.
pub fn sface_input(img: &RgbImage, landmarks: &[[f32; 2]; 5]) -> Vec<f32> {
    let [a, b, tx, ty] = similarity(landmarks, &ALIGNED);
    let det = a * a + b * b;
    let plane = ALIGNED_SIZE * ALIGNED_SIZE;
    let mut data = vec![0.0; 3 * plane];
    if det <= f32::EPSILON {
        return data;
    }
    for v in 0..ALIGNED_SIZE {
        for u in 0..ALIGNED_SIZE {
            // From the square back into the picture.
            let (du, dv) = (u as f32 - tx, v as f32 - ty);
            let rgb = bilinear(img, (a * du + b * dv) / det, (a * dv - b * du) / det);
            let i = v * ALIGNED_SIZE + u;
            data[i] = rgb[0];
            data[plane + i] = rgb[1];
            data[2 * plane + i] = rgb[2];
        }
    }
    data
}

fn bilinear(img: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (w, h) = (i64::from(img.width()), i64::from(img.height()));
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let at = |px: i64, py: i64| -> [f32; 3] {
        if px < 0 || py < 0 || px >= w || py >= h {
            return [0.0; 3];
        }
        let p = img.get_pixel(px as u32, py as u32);
        [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]
    };
    let (p00, p10, p01, p11) = (at(x0, y0), at(x0 + 1, y0), at(x0, y0 + 1), at(x0 + 1, y0 + 1));
    std::array::from_fn(|c| {
        let top = p00[c] + (p10[c] - p00[c]) * fx;
        let bottom = p01[c] + (p11[c] - p01[c]) * fx;
        top + (bottom - top) * fy
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_finds_the_scale_turn_and_shift() {
        let (a, b, tx, ty) = (1.7f32 * 0.4f32.cos(), 1.7 * 0.4f32.sin(), 120.0, -35.0);
        let moved = ALIGNED.map(|[x, y]| [a * x - b * y + tx, b * x + a * y + ty]);
        let back = similarity(&moved, &ALIGNED);
        // Applied to the moved points, it gives the template again.
        for (p, q) in moved.iter().zip(ALIGNED) {
            let x = back[0] * p[0] - back[1] * p[1] + back[2];
            let y = back[1] * p[0] + back[0] * p[1] + back[3];
            assert!((x - q[0]).abs() < 1e-3 && (y - q[1]).abs() < 1e-3, "{x},{y} vs {q:?}");
        }
    }

    #[test]
    fn a_face_already_in_place_is_cut_out_as_it_is() {
        let img = RgbImage::from_fn(112, 112, |x, y| image::Rgb([x as u8, y as u8, 200]));
        let data = sface_input(&img, &ALIGNED);
        let plane = ALIGNED_SIZE * ALIGNED_SIZE;
        let i = 60 * ALIGNED_SIZE + 30;
        assert!((data[i] - 30.0).abs() < 0.01);
        assert!((data[plane + i] - 60.0).abs() < 0.01);
        assert!((data[2 * plane + i] - 200.0).abs() < 0.01);
    }

    #[test]
    fn yunet_input_is_bgr_planes_padded_to_32() {
        let img = RgbImage::from_pixel(40, 20, image::Rgb([1, 2, 3]));
        let (data, h, w) = yunet_input(&img);
        assert_eq!((h, w), (32, 64));
        let plane = h * w;
        assert_eq!((data[0], data[plane], data[2 * plane]), (3.0, 2.0, 1.0));
        // The padding is black.
        assert_eq!(data[50], 0.0);
    }

    #[test]
    fn yunet_faces_reads_cells_and_keeps_each_face_once() {
        // An input 64 wide: 8 cells a row at stride 8. One face in cell 9
        // (row 1, column 1), seen again (weaker, almost the same box) in
        // cell 10; stride 16 and 32 see nothing.
        let mut cls = vec![0.0; 64];
        let mut obj = vec![0.0; 64];
        let mut bbox = vec![0.0; 64 * 4];
        let kps = vec![0.5; 64 * 10];
        for (cell, score) in [(9, 0.81), (10, 0.64)] {
            cls[cell] = score;
            obj[cell] = 1.0;
            bbox[cell * 4..cell * 4 + 4].copy_from_slice(&[0.5, 0.5, 3f32.ln(), 3f32.ln()]);
        }
        bbox[10 * 4] = -0.5; // centred on the same spot as cell 9
        let none = StrideOut { cls: &[], obj: &[], bbox: &[], kps: &[] };
        let outputs = [StrideOut { cls: &cls, obj: &obj, bbox: &bbox, kps: &kps }, none, none];
        let faces = yunet_faces(&outputs, 64, 0.6);
        assert_eq!(faces.len(), 1);
        let f = &faces[0];
        assert!((f.score - 0.9).abs() < 1e-4);
        // Centre (1.5, 1.5) cells = (12, 12) px, 24 px across.
        assert_eq!(f.bbox, [0.0, 0.0, 24.0, 24.0]);
        assert_eq!(f.landmarks[0], [12.0, 12.0]);
    }
}
