//! Who is on screen when, from the faces in sampled frames and the cast's
//! photos ([`super`]). Each face goes to the cast member whose photos it is
//! closest to, if close enough. Each match gets a weight from how close it
//! is, how far ahead of the next-best cast member, how big the face is and
//! how sure the detector was. The film's surest faces then join the photos
//! (the cast's look in this film: age, make-up, light) and everything is
//! matched again; matches that hold over a few frames become spans.

use serde::{Deserialize, Serialize};

/// Numbers in a face's signature (SFace's output).
pub const DIM: usize = 128;
pub type Signature = [f32; DIM];

/// Similarities (cosine) below this are no match; from `SURE` a match counts
/// fully. SFace's own line between the same person and another is 0.363.
const BARELY: f32 = 0.30;
const SURE: f32 = 0.60;
/// How far ahead of the next-best cast member a match must be to count fully.
const MARGIN: f32 = 0.10;
/// Faces this tall (pixels) count little, from `CLEAR_PX` fully.
const SMALL_PX: f32 = 20.0;
const CLEAR_PX: f32 = 80.0;
/// The detector's score where a face starts to count, and counts fully.
const DETECTOR_LOW: f32 = 0.6;
const DETECTOR_HIGH: f32 = 0.95;
/// The weakest span kept: below it nobody is named.
pub const NAME_AT: f32 = 0.45;
/// Matches weaker than this don't make or extend a span.
const HIT: f32 = 0.15;
/// The longest gap a span bridges: names stay over a cutaway or a glance
/// away.
const JOIN_MS: i64 = 10_000;
/// Faces at least this sure join their cast member's photos, at most
/// `LEARN_MAX`, and only with `LEARN_MIN` of them.
const LEARN_FROM: f32 = 0.75;
const LEARN_MAX: usize = 30;
const LEARN_MIN: usize = 3;
/// Faces smaller than this can't be judged for [`quality`].
const JUDGED_PX: f32 = 32.0;

pub fn similarity(a: &Signature, b: &Signature) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// A face seen in a frame, and whom it was matched to.
#[derive(Debug, Clone)]
pub struct Face {
    pub signature: Signature,
    /// Height in pixels, in the frame as it was looked at.
    pub height: f32,
    /// The detector's score.
    pub score: f32,
    /// Index into the cast.
    pub person: Option<usize>,
    /// The match's weight, 0-1.
    pub confidence: f32,
    /// The closest any cast member's photo came, matched or not.
    pub best: f32,
}

impl Face {
    pub fn new(signature: Signature, height: f32, score: f32) -> Face {
        Face { signature, height, score, person: None, confidence: 0.0, best: 0.0 }
    }
}

/// The faces of one sampled frame, `ms` into the file.
#[derive(Debug, Clone)]
pub struct Frame {
    pub ms: i64,
    pub faces: Vec<Face>,
}

/// A stretch where a cast member is on screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub start_ms: i64,
    pub end_ms: i64,
    /// Index into the cast.
    pub person: usize,
    pub confidence: f32,
}

/// One match's weight, 0-1. Each part scales it down from 1.
pub fn confidence(similarity: f32, second: f32, height: f32, score: f32) -> f32 {
    let close = ((similarity - BARELY) / (SURE - BARELY)).clamp(0.0, 1.0).sqrt();
    let ahead = ((similarity - second) / MARGIN).clamp(0.0, 1.0);
    let size = ((height - SMALL_PX) / (CLEAR_PX - SMALL_PX)).clamp(0.0, 1.0);
    let sure = ((score - DETECTOR_LOW) / (DETECTOR_HIGH - DETECTOR_LOW)).clamp(0.0, 1.0);
    close * (0.35 + 0.65 * ahead) * (0.5 + 0.5 * size) * (0.6 + 0.4 * sure)
}

/// Gives every face its likeliest cast member, by their photos' signatures
/// (`refs`, one list per cast member; empty without a usable photo). In each
/// frame the closest pairs go first and a cast member is matched once.
pub fn assign(frames: &mut [Frame], refs: &[Vec<Signature>]) {
    for frame in frames {
        let per: Vec<Vec<f32>> = frame
            .faces
            .iter()
            .map(|f| {
                refs.iter()
                    .map(|r| r.iter().map(|s| similarity(&f.signature, s)).fold(f32::NEG_INFINITY, f32::max))
                    .collect()
            })
            .collect();
        for (face, sims) in frame.faces.iter_mut().zip(&per) {
            face.person = None;
            face.confidence = 0.0;
            face.best = sims.iter().copied().fold(0.0, f32::max);
        }
        let mut pairs: Vec<(f32, usize, usize)> = per
            .iter()
            .enumerate()
            .flat_map(|(i, sims)| sims.iter().enumerate().filter(|(_, s)| **s >= BARELY).map(move |(j, s)| (*s, i, j)))
            .collect();
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut face_taken = vec![false; frame.faces.len()];
        let mut person_taken = vec![false; refs.len()];
        for (sim, i, j) in pairs {
            if face_taken[i] || person_taken[j] {
                continue;
            }
            face_taken[i] = true;
            person_taken[j] = true;
            let second = per[i].iter().enumerate().filter(|(k, _)| *k != j).map(|(_, s)| *s).fold(0.0, f32::max);
            let face = &mut frame.faces[i];
            face.person = Some(j);
            face.confidence = confidence(sim, second, face.height, face.score);
        }
    }
}

/// Each cast member's photos with their surest faces in these frames added.
pub fn learn_look(frames: &[Frame], refs: &[Vec<Signature>]) -> Vec<Vec<Signature>> {
    refs.iter()
        .enumerate()
        .map(|(p, photos)| {
            let mut sure: Vec<&Face> = frames
                .iter()
                .flat_map(|f| &f.faces)
                .filter(|f| f.person == Some(p) && f.confidence >= LEARN_FROM)
                .collect();
            if sure.len() < LEARN_MIN {
                return photos.clone();
            }
            sure.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
            photos.iter().copied().chain(sure.iter().take(LEARN_MAX).map(|f| f.signature)).collect()
        })
        .collect()
}

/// Spans of each of `people` cast members, from frames in order of time,
/// `step_ms` apart. A span's confidence is the mean of its three best
/// matches, scaled by how many frames agree: one alone gives about 75 % of
/// it, three about 90 %. Spans under [`NAME_AT`] are left out.
pub fn spans(frames: &[Frame], people: usize, step_ms: i64) -> Vec<Span> {
    let mut out = Vec::new();
    for person in 0..people {
        let mut run: Vec<(i64, f32)> = Vec::new();
        let hits = frames.iter().flat_map(|frame| {
            frame
                .faces
                .iter()
                .filter(|f| f.person == Some(person) && f.confidence >= HIT)
                .map(|f| (frame.ms, f.confidence))
        });
        for hit in hits.map(Some).chain([None]) {
            let ends = match (hit, run.last()) {
                (Some((ms, _)), Some((last, _))) => ms - last > JOIN_MS,
                (None, Some(_)) => true,
                _ => false,
            };
            if ends {
                out.extend(span_of(&run, person, step_ms));
                run.clear();
            }
            run.extend(hit);
        }
    }
    out.sort_by_key(|s| (s.start_ms, s.person));
    out
}

fn span_of(run: &[(i64, f32)], person: usize, step_ms: i64) -> Option<Span> {
    let (first, last) = (run.first()?.0, run.last()?.0);
    let mut best: Vec<f32> = run.iter().map(|h| h.1).collect();
    best.sort_by(|a, b| b.total_cmp(a));
    best.truncate(3);
    let agree = 1.0 - (-(run.len() as f32) / 2.0).exp();
    let confidence = best.iter().sum::<f32>() / best.len() as f32 * (0.55 + 0.45 * agree);
    (confidence >= NAME_AT).then(|| Span {
        start_ms: (first - step_ms / 2).max(0),
        end_ms: last + step_ms / 2,
        person,
        confidence,
    })
}

/// How far the matches can be trusted, 0-1: the mean weight of the faces
/// big enough to judge that look like someone in the cast. Faces like nobody
/// in it (extras, passers-by) count neither way. `None` without such faces.
pub fn quality(frames: &[Frame]) -> Option<f32> {
    let judged: Vec<f32> = frames
        .iter()
        .flat_map(|f| &f.faces)
        .filter(|f| f.height >= JUDGED_PX && f.best >= BARELY)
        .map(|f| f.confidence)
        .collect();
    (!judged.is_empty()).then(|| judged.iter().sum::<f32>() / judged.len() as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit signature mostly along `axis`, a little along `next`.
    fn sig(axis: usize, next: f32) -> Signature {
        let mut s = [0.0; DIM];
        s[axis] = 1.0;
        s[(axis + 1) % DIM] = next;
        let n = (1.0 + next * next).sqrt();
        s.map(|v| v / n)
    }

    fn face(axis: usize, next: f32) -> Face {
        Face::new(sig(axis, next), 120.0, 0.95)
    }

    #[test]
    fn a_clear_match_counts_fully_and_a_weak_one_hardly() {
        assert!((confidence(0.8, 0.1, 120.0, 0.95) - 1.0).abs() < 1e-6);
        assert!(confidence(0.32, 0.1, 120.0, 0.95) < 0.3);
        // Small faces and close calls count for less.
        assert!(confidence(0.8, 0.1, 24.0, 0.95) < 0.6);
        assert!(confidence(0.8, 0.78, 120.0, 0.95) < 0.5);
    }

    #[test]
    fn each_cast_member_is_matched_once_per_frame() {
        let refs = vec![vec![sig(0, 0.0)], vec![sig(5, 0.0)], vec![]];
        // Two faces like cast member 0 (the second less so), one like nobody.
        let mut frames = vec![Frame { ms: 0, faces: vec![face(0, 0.2), face(0, 0.9), face(40, 0.0)] }];
        assign(&mut frames, &refs);
        let people: Vec<_> = frames[0].faces.iter().map(|f| f.person).collect();
        assert_eq!(people, vec![Some(0), None, None]);
        assert!(frames[0].faces[0].confidence > 0.9);
        assert_eq!(frames[0].faces[2].best, 0.0);
    }

    #[test]
    fn spans_bridge_short_gaps_and_end_at_long_ones() {
        let refs = vec![vec![sig(0, 0.0)]];
        let at = [0, 4_000, 12_000, 40_000, 44_000, 48_000];
        let mut frames: Vec<Frame> = at.iter().map(|&ms| Frame { ms, faces: vec![face(0, 0.1)] }).collect();
        assign(&mut frames, &refs);
        let spans = spans(&frames, 1, 4_000);
        let edges: Vec<_> = spans.iter().map(|s| (s.start_ms, s.end_ms)).collect();
        assert_eq!(edges, vec![(0, 14_000), (38_000, 50_000)]);
        assert!(spans.iter().all(|s| s.person == 0 && s.confidence > 0.85));
    }

    #[test]
    fn one_weak_frame_names_nobody() {
        let refs = vec![vec![sig(0, 0.0)]];
        // Similarity about 0.37: a match, but a weak one.
        let mut frames = vec![Frame { ms: 0, faces: vec![face(0, 2.5)] }];
        assign(&mut frames, &refs);
        assert_eq!(frames[0].faces[0].person, Some(0));
        assert!(spans(&frames, 1, 4_000).is_empty());
    }

    #[test]
    fn the_surest_faces_join_the_photos() {
        let refs = vec![vec![sig(0, 0.0)], vec![sig(9, 0.0)]];
        let mut frames: Vec<Frame> = (0..4).map(|n| Frame { ms: n * 4_000, faces: vec![face(0, 0.3)] }).collect();
        assign(&mut frames, &refs);
        let learned = learn_look(&frames, &refs);
        assert_eq!(learned[0].len(), 5);
        assert_eq!(learned[1].len(), 1);
    }

    #[test]
    fn quality_leaves_out_faces_like_nobody() {
        let refs = vec![vec![sig(0, 0.0)]];
        let mut frames = vec![Frame { ms: 0, faces: vec![face(0, 0.1), face(60, 0.0)] }];
        assign(&mut frames, &refs);
        let q = quality(&frames).unwrap();
        assert!(q > 0.9, "{q}");
        assert_eq!(quality(&[]), None);
    }
}
