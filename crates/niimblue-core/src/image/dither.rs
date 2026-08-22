//! Monochrome post-processing.
//!
//! Algorithm-for-algorithm port of the reference web implementation:
//! simple threshold, ordered Bayer dithering (2×2/4×4/8×8) and error
//! diffusion (Floyd–Steinberg, Jarvis–Judice–Ninke, Stucki, Atkinson),
//! all operating on grayscale buffers.

use crate::error::Result;
use crate::model::PostProcess;

/// Simple binary threshold.
pub fn threshold(image: &mut [u8], threshold: u8) {
    for px in image {
        *px = if *px < threshold { 0 } else { 255 };
    }
}

const BAYER_2: [[u8; 2]; 2] = [[0, 2], [3, 1]];
const BAYER_4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
const BAYER_8: [[u8; 8]; 8] = [
    [0, 48, 12, 60, 3, 51, 15, 63],
    [32, 16, 44, 28, 35, 19, 47, 31],
    [8, 56, 4, 52, 11, 59, 7, 55],
    [40, 24, 36, 20, 43, 27, 39, 23],
    [2, 50, 14, 62, 1, 49, 13, 61],
    [34, 18, 46, 30, 33, 17, 45, 29],
    [10, 58, 6, 54, 9, 57, 5, 53],
    [42, 26, 38, 22, 41, 25, 37, 21],
];

/// Ordered Bayer dithering with pattern size 2 / 4 / 8.
pub fn bayer(px: &mut [u8], width: u32, height: u32, pattern_size: u8) {
    let dim = pattern_size as usize;
    let scale = (dim * dim) as f32;
    let matrix: &[[u8; 8]] = match pattern_size {
        2 => &BAYER_2.map(|row| [row[0], row[1], 0, 0, 0, 0, 0, 0]),
        4 => &BAYER_4.map(|row| [row[0], row[1], row[2], row[3], 0, 0, 0, 0]),
        _ => &BAYER_8,
    };
    for y in 0..height as usize {
        let row = matrix[y % dim];
        for x in 0..width as usize {
            let t = ((f32::from(row[x % dim]) + 0.5) / scale) * 255.0;
            let i = y * width as usize + x;
            px[i] = if f32::from(px[i]) > t { 255 } else { 0 };
        }
    }
}

/// One entry of a diffusion kernel: weight applied at (dx, dy).
#[derive(Clone, Copy)]
struct DiffuseEntry {
    dx: isize,
    dy: isize,
    weight: f32,
}

struct Diffuser {
    kernel: Vec<DiffuseEntry>,
    reversed: Vec<DiffuseEntry>,
}

impl Diffuser {
    /// Build from a weight grid like the reference `createDiffuser`:
    /// `denom` divides each weight, `normalize` rescales so weights sum to 1.
    fn new(denom: f32, grid: &[&[f32]], normalize: bool) -> Self {
        let cols = grid[0].len();
        let origin_col = cols / 2;
        let mut entries: Vec<DiffuseEntry> = Vec::new();
        for (r, row) in grid.iter().enumerate() {
            for (c, &w) in row.iter().enumerate() {
                if r == 0 && c == origin_col {
                    continue;
                }
                if w == 0.0 {
                    continue;
                }
                entries.push(DiffuseEntry {
                    dx: c as isize - origin_col as isize,
                    dy: r as isize,
                    weight: w / denom,
                });
            }
        }
        let sum: f32 = entries.iter().map(|e| e.weight).sum();
        if normalize && sum != 0.0 {
            for e in &mut entries {
                e.weight /= sum;
            }
        }
        let reversed: Vec<DiffuseEntry> = entries
            .iter()
            .map(|e| DiffuseEntry {
                dx: -e.dx,
                dy: e.dy,
                weight: e.weight,
            })
            .collect();
        Self {
            kernel: entries,
            reversed,
        }
    }

    fn run(&self, px: &mut [u8], width: u32, height: u32, threshold: u8) {
        let w = width as usize;
        let mut buffer: Vec<f32> = px.iter().map(|v| f32::from(*v)).collect();
        let t = f32::from(threshold);

        for y in 0..height as usize {
            let reverse = (y & 1) == 1;
            let active = if reverse {
                &self.reversed
            } else {
                &self.kernel
            };
            for step in 0..w {
                let x = if reverse { w - 1 - step } else { step };
                let index = y * w + x;
                let old = buffer[index];
                let value: f32 = if old < t { 0.0 } else { 255.0 };
                let error = old - value;
                px[index] = value as u8;
                if error != 0.0 {
                    for entry in active {
                        let nx = x as isize + entry.dx;
                        let ny = y as isize + entry.dy;
                        if nx >= 0 && nx < w as isize && ny >= 0 && ny < height as isize {
                            buffer[ny as usize * w + nx as usize] += error * entry.weight;
                        }
                    }
                }
            }
        }
    }
}

/// Floyd–Steinberg (4 neighbours, denominator 16).
fn floyd_steinberg() -> Diffuser {
    Diffuser::new(16.0, &[&[0.0, 0.0, 7.0], &[3.0, 5.0, 1.0]], true)
}

/// Jarvis–Judice–Ninke (12 neighbours, denominator 48).
fn jjn() -> Diffuser {
    Diffuser::new(
        48.0,
        &[
            &[0.0, 0.0, 0.0, 7.0, 5.0],
            &[3.0, 5.0, 7.0, 5.0, 3.0],
            &[1.0, 3.0, 5.0, 3.0, 1.0],
        ],
        true,
    )
}

/// Stucki (12 neighbours, denominator 42).
fn stucki() -> Diffuser {
    Diffuser::new(
        42.0,
        &[
            &[0.0, 0.0, 0.0, 8.0, 4.0],
            &[2.0, 4.0, 8.0, 4.0, 2.0],
            &[1.0, 2.0, 4.0, 2.0, 1.0],
        ],
        true,
    )
}

/// Atkinson (6 neighbours, 1/8 each; 2/8 of the error is discarded).
fn atkinson() -> Diffuser {
    Diffuser::new(
        8.0,
        &[
            &[0.0, 0.0, 0.0, 1.0, 1.0],
            &[0.0, 1.0, 1.0, 1.0, 0.0],
            &[0.0, 0.0, 1.0, 0.0, 0.0],
        ],
        false,
    )
}

/// Apply the requested post-processing to a grayscale buffer.
pub fn apply(px: &mut [u8], width: u32, height: u32, effect: PostProcess, thr: u8) -> Result<()> {
    match effect {
        PostProcess::Threshold => threshold(px, thr),
        PostProcess::Bayer2 => bayer(px, width, height, 2),
        PostProcess::Bayer4 => bayer(px, width, height, 4),
        PostProcess::Bayer8 => bayer(px, width, height, 8),
        // "dither" in the Node version is Atkinson error diffusion.
        PostProcess::Dither => atkinson().run(px, width, height, thr),
        PostProcess::FloydSteinberg => floyd_steinberg().run(px, width, height, thr),
        PostProcess::Jjn => jjn().run(px, width, height, thr),
        PostProcess::Stucki => stucki().run(px, width, height, thr),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bayer_keeps_avg_tint() {
        // Half-gray block; dithering should produce roughly 50% black.
        let mut px = vec![128u8; 16 * 16];
        bayer(&mut px, 16, 16, 4);
        let black = px.iter().filter(|v| **v == 0).count();
        assert!((93..=163).contains(&black), "black={black}");
    }

    #[test]
    fn threshold_basic() {
        let mut px = vec![200u8, 100, 10];
        threshold(&mut px, 128);
        assert_eq!(px, vec![255, 0, 0]);
    }

    #[test]
    fn error_diffusion_turns_gray_into_bw() {
        let mut px = vec![128u8; 32 * 32];
        floyd_steinberg().run(&mut px, 32, 32, 128);
        assert!(px.iter().all(|v| *v == 0 || *v == 255));
        // Roughly half the area stays black.
        let black = px.iter().filter(|v| **v == 0).count();
        assert!((400..=624).contains(&black), "black={black}");
    }

    #[test]
    fn atkinson_discards_error() {
        let mut px = vec![128u8; 32 * 32];
        atkinson().run(&mut px, 32, 32, 128);
        // Atkinson keeps the image brighter: never more black pixels than FS
        // (equality possible in the all-128k input because every neighbor
        // receives an even share of the error).
        let black = px.iter().filter(|v| **v == 0).count();
        assert!(black <= 512, "black={black}");
    }

    #[test]
    fn apply_dither_is_binary() {
        let mut px = vec![64u8, 128, 200, 32];
        apply(&mut px, 4, 1, PostProcess::Dither, 128).unwrap();
        assert!(px.iter().all(|v| *v == 0 || *v == 255));
    }
}
