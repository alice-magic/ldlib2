//! `client.font.glyph.DistanceTransform` — the picture of a glyph as distances to its outline.
//!
//! A picture of a letter is right at one size. How far each pixel is from the edge of the letter is right
//! at any, for a shader finds the edge again wherever it falls between two pixels. That is one atlas for
//! text of every size, turned or zoomed.
//!
//! In a [`Bitmap`] that is such a field [`ON_EDGE`] is the outline, more is inside, and a pixel of distance
//! is `ON_EDGE / spread` steps.
//!
//! A [`Bitmap`] knows how large it is, and is refused when its bytes are not as many. Java hands three
//! arguments around, and throws where they do not fit.

use std::f32::consts::SQRT_2;

/// `ON_EDGE` — what a field has where the outline is.
pub const ON_EDGE: u8 = 128;

/// Instead of an infinity, so that the difference of two is a number.
const FAR: f32 = 1e20;

/// A picture of one byte for each pixel, row by row from the top.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bitmap {
    width: usize,
    height: usize,
    data: Vec<u8>,
}

impl Bitmap {
    /// `None` when `data` has not one byte for each pixel.
    pub fn new(width: usize, height: usize, data: Vec<u8>) -> Option<Self> {
        (width.checked_mul(height) == Some(data.len())).then_some(Self {
            width,
            height,
            data,
        })
    }

    /// One whose every pixel is worked out from where it is.
    pub fn from_fn(width: usize, height: usize, pixel: impl Fn(usize, usize) -> u8) -> Self {
        let rows = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        let data = rows.map(|(x, y)| pixel(x, y)).collect();
        Self {
            width,
            height,
            data,
        }
    }

    /// How many pixels are in a row.
    pub fn width(&self) -> usize {
        self.width
    }

    /// How many rows there are.
    pub fn height(&self) -> usize {
        self.height
    }

    /// The pixels.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// One pixel, and zero outside.
    pub fn get(&self, x: usize, y: usize) -> u8 {
        let is_inside = x < self.width && y < self.height;
        if is_inside {
            self.data[y * self.width + x]
        } else {
            0
        }
    }

    /// Whether there is nothing on it, or it has no pixels.
    pub fn is_blank(&self) -> bool {
        self.data.iter().all(|pixel| *pixel == 0)
    }

    /// `upscale` — every pixel as a square of `factor` by `factor`. A letter eight pixels tall is too coarse
    /// to say how far it is to its edge.
    pub fn upscaled(&self, factor: usize) -> Self {
        let factor = factor.max(1);
        Self::from_fn(self.width * factor, self.height * factor, |x, y| {
            self.get(x / factor, y / factor)
        })
    }

    /// `fromMask` — the field of a picture with hard edges, where a pixel is inside from 128 on. It is
    /// `padding` pixels larger on every side, for the field to fall off on.
    pub fn field_of_mask(&self, padding: usize, spread: f32) -> Self {
        let (width, height) = (self.width + padding * 2, self.height + padding * 2);
        let is_inside = |index: usize| {
            let (x, y) = (index % width, index / width);
            x >= padding && y >= padding && self.get(x - padding, y - padding) >= ON_EDGE
        };
        let to = |wanted: bool| {
            let seeds = (0..width * height).map(|index| seed(is_inside(index) == wanted));
            nearest(seeds.collect(), width).0
        };
        let (inside, outside) = (to(true), to(false));
        let distances = inside.iter().zip(&outside);
        Self {
            width,
            height,
            data: distances
                .map(|(inside, outside)| encode(outside.sqrt() - inside.sqrt(), spread))
                .collect(),
        }
    }

    /// `fromCoverage` — the field of a picture with smooth edges, where a pixel is how much of it is covered.
    ///
    /// That says where in a pixel the outline is, and with it the field has no steps in it however large
    /// the text is drawn. After Gustavson and Strand: how the coverage changes around a pixel is which way
    /// the edge goes, and how much there is of it is how far in the edge is.
    pub fn field_of_coverage(&self, padding: usize, spread: f32) -> Self {
        let (width, height) = (self.width + padding * 2, self.height + padding * 2);
        let padded = Self::from_fn(width, height, |x, y| {
            let is_in = x >= padding && y >= padding;
            if is_in {
                self.get(x - padding, y - padding)
            } else {
                0
            }
        });
        let covered: Vec<f32> = padded.data.iter().map(|c| f32::from(*c) / 255.0).collect();
        let cover = Cover {
            covered: &covered,
            width,
        };
        if !covered.iter().any(|a| *a > 0.0 && *a < 1.0) {
            return self.field_of_mask(padding, spread);
        }
        // How far each pixel on the edge is from it, more being further in. Where the edge runs between two
        // pixels neither is partly covered, and half a pixel is what it is.
        let edges: Vec<Option<f32>> = covered
            .iter()
            .enumerate()
            .map(|(index, a)| match *a {
                a if a > 0.0 && a < 1.0 => Some(-cover.offset(index)),
                a if cover.is_at_edge(index) => Some(if a >= 0.5 { 0.5 } else { -0.5 }),
                _ => None,
            })
            .collect();
        let seeds = edges.iter().map(|edge| seed(edge.is_some())).collect();
        let (distances, seeds) = nearest(seeds, width);
        let pixels = covered.iter().zip(distances.iter().zip(seeds));
        Self {
            width,
            height,
            data: pixels
                .map(|(a, (distance, seed))| {
                    let side = if *a >= 0.5 { 1.0 } else { -1.0 };
                    encode(
                        side * distance.sqrt() + edges[seed].unwrap_or_default(),
                        spread,
                    )
                })
                .collect(),
        }
    }
}

fn seed(is_seed: bool) -> f32 {
    if is_seed { 0.0 } else { FAR }
}

/// A distance in pixels as a byte of a field.
fn encode(distance: f32, spread: f32) -> u8 {
    let edge = f32::from(ON_EDGE);
    // Rounded as Java does it, up from a half.
    (edge + distance * edge / spread + 0.5).floor() as u8
}

/// How much of each pixel is covered.
struct Cover<'a> {
    covered: &'a [f32],
    width: usize,
}

impl Cover<'_> {
    /// The pixels left, right, above and below, as far as there are any.
    fn neighbours(&self, index: usize) -> [Option<usize>; 4] {
        let x = index % self.width;
        [
            (x > 0).then(|| index - 1),
            (x + 1 < self.width).then_some(index + 1),
            index.checked_sub(self.width),
            Some(index + self.width).filter(|below| *below < self.covered.len()),
        ]
    }

    /// `touchesOtherSide`.
    fn is_at_edge(&self, index: usize) -> bool {
        let is_inside = |index: usize| self.covered[index] >= 0.5;
        let neighbours = self.neighbours(index).into_iter().flatten();
        neighbours
            .into_iter()
            .any(|other| is_inside(other) != is_inside(index))
    }

    /// `edgeOffset` — from the middle of a pixel to the outline through it, less than zero when the middle
    /// is inside.
    fn offset(&self, index: usize) -> f32 {
        let a = self.covered[index];
        let [Some(_), Some(_), Some(above), Some(below)] = self.neighbours(index) else {
            return 0.5 - a;
        };
        let row = |middle: usize| {
            [
                self.covered[middle - 1],
                self.covered[middle],
                self.covered[middle + 1],
            ]
        };
        let ([a0, a1, a2], [b0, _, b2], [c0, c1, c2]) = (row(above), row(index), row(below));
        let across = a2 + SQRT_2 * b2 + c2 - a0 - SQRT_2 * b0 - c0;
        let down = c0 + SQRT_2 * c1 + c2 - a0 - SQRT_2 * a1 - a2;
        if across == 0.0 || down == 0.0 {
            return 0.5 - a;
        }
        let length = across.hypot(down);
        let (across, down) = ((across / length).abs(), (down / length).abs());
        // It is the same in all eight directions.
        let (long, short) = (across.max(down), across.min(down));
        let corner = 0.5 * short / long;
        if a < corner {
            0.5 * (long + short) - (2.0 * long * short * a).sqrt()
        } else if a < 1.0 - corner {
            (0.5 - a) * long
        } else {
            (2.0 * long * short * (1.0 - a)).sqrt() - 0.5 * (long + short)
        }
    }
}

/// `transform` — from every pixel, the squared distance to the nearest seed and which one that is. After
/// Felzenszwalb and Huttenlocher: once down each column, and then along the rows of that.
fn nearest(seeds: Vec<f32>, width: usize) -> (Vec<f32>, Vec<usize>) {
    let mut field = seeds;
    let mut from = vec![0; field.len()];
    let height = field.len().checked_div(width).unwrap_or(0);
    for x in 0..width {
        let column: Vec<f32> = (0..height).map(|y| field[y * width + x]).collect();
        for (y, (distance, source)) in line(&column).into_iter().enumerate() {
            field[y * width + x] = distance;
            from[y * width + x] = source * width + x;
        }
    }
    for y in 0..height {
        let row = y * width..(y + 1) * width;
        let sources = from[row.clone()].to_vec();
        for (x, (distance, source)) in line(&field[row.clone()]).into_iter().enumerate() {
            field[row.start + x] = distance;
            from[row.start + x] = sources[source];
        }
    }
    (field, from)
}

/// `transform1d` — for each place in a line, the least of the squared distance to another plus what that
/// has, and which other. What each place has around it is a parabola, and this walks along the lowest ones.
fn line(source: &[f32]) -> Vec<(f32, usize)> {
    let square = |at: usize| (at * at) as f32;
    let crossing = |a: usize, b: usize| {
        ((source[b] + square(b)) - (source[a] + square(a))) / (2.0 * (b as f32 - a as f32))
    };
    // The parabolas that are lowest somewhere, and from where on.
    let mut hull: Vec<(usize, f32)> = Vec::with_capacity(source.len());
    for at in 0..source.len() {
        let mut start = -FAR;
        while let Some((last, since)) = hull.last() {
            start = crossing(*last, at);
            if start > *since {
                break;
            }
            hull.pop();
            start = -FAR;
        }
        hull.push((at, start));
    }
    let mut own = 0;
    let places = (0..source.len()).map(|at| {
        while hull
            .get(own + 1)
            .is_some_and(|(_, since)| *since < at as f32)
        {
            own += 1;
        }
        let nearest = hull[own].0;
        (square(at.abs_diff(nearest)) + source[nearest], nearest)
    });
    places.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The nearest seed by looking at all of them.
    fn slow(seeds: &[f32], width: usize) -> Vec<f32> {
        let at = |index: usize| ((index % width) as f32, (index / width) as f32);
        let from = |index| {
            let (x, y) = at(index);
            let all = seeds.iter().enumerate().map(|(other, value)| {
                let (a, b) = at(other);
                (x - a).powi(2) + (y - b).powi(2) + value
            });
            all.fold(f32::MAX, f32::min)
        };
        (0..seeds.len()).map(from).collect()
    }

    #[test]
    fn the_nearest_seed_is_the_nearest_seed() {
        let mut rng = crate::utils::Rng::from_seed(5);
        for (width, height) in [(1, 1), (1, 9), (9, 1), (7, 5), (12, 13)] {
            let mut seeds: Vec<f32> = (0..width * height)
                .map(|_| seed(rng.next_f32() < 0.1))
                .collect();
            seeds[0] = 0.0;
            let (distances, sources) = nearest(seeds.clone(), width);
            assert_eq!(distances, slow(&seeds, width), "{width} by {height}");
            assert!(sources.iter().all(|source| seeds[*source] == 0.0));
        }
        assert_eq!(nearest(Vec::new(), 0), (Vec::new(), Vec::new()));
    }

    #[test]
    fn a_mask_has_its_edge_between_its_pixels() {
        let square = Bitmap::from_fn(4, 4, |_, _| 255);
        let field = square.field_of_mask(3, 3.0);
        assert_eq!((field.width(), field.height()), (10, 10));
        // One pixel out and one pixel in are as far from the edge between them.
        let row: Vec<u8> = (0..10).map(|x| field.get(x, 5)).collect();
        assert_eq!(row[2..4], [85, 171]);
        assert_eq!(row.iter().rev().copied().collect::<Vec<_>>(), row);
        assert_eq!((row[0], field.get(0, 0)), (0, 0));
        // Nothing at all is far outside, and all of it far inside.
        assert!(
            Bitmap::from_fn(3, 3, |_, _| 0)
                .field_of_mask(1, 1.0)
                .is_blank()
        );
        let empty = Bitmap::default().field_of_mask(0, 1.0);
        assert_eq!((empty.width(), empty.data().len()), (0, 0));
    }

    #[test]
    fn coverage_says_where_in_a_pixel_the_edge_is() {
        // An upright edge a quarter into the fifth pixel.
        let edge = |x: usize, _: usize| match x {
            0..=3 => 255,
            4 => 64,
            _ => 0,
        };
        let field = Bitmap::from_fn(9, 9, edge).field_of_coverage(0, 8.0);
        let distance = |x: usize| (f32::from(field.get(x, 4)) - 128.0) / 16.0;
        for x in 1..8 {
            let wanted = 4.25 - (x as f32 + 0.5);
            // The last pixel that is all inside counts as half a pixel from the edge, wherever that is.
            let error = if x < 4 { 0.25 } else { 0.0 };
            assert!(
                (distance(x) - wanted).abs() < error + 0.05,
                "{x}: {}",
                distance(x)
            );
        }
        // With hard edges both ways are the same.
        let hard = Bitmap::from_fn(5, 5, |x, _| if x < 2 { 255 } else { 0 });
        assert_eq!(hard.field_of_coverage(2, 2.0), hard.field_of_mask(2, 2.0));
    }

    #[test]
    fn a_slanted_edge_is_smooth() {
        // A disc, by how much of each pixel is in it.
        let covered = |x: usize, y: usize| {
            let part = |at: usize, step: usize| at as f32 + (step as f32 + 0.5) / 8.0 - 12.0;
            let steps = (0..64).filter(|step| {
                let (a, b) = (part(x, step % 8), part(y, step / 8));
                a.hypot(b) < 8.0
            });
            (steps.count() * 255 / 64) as u8
        };
        let field = Bitmap::from_fn(24, 24, covered).field_of_coverage(0, 6.0);
        for (x, y) in [(12, 4), (18, 6), (5, 8), (17, 17), (7, 15)] {
            let from_middle = (x as f32 - 11.5).hypot(y as f32 - 11.5);
            let distance = (f32::from(field.get(x, y)) - 128.0) * 6.0 / 128.0;
            let wanted = 8.0 - from_middle;
            assert!(
                (distance - wanted).abs() < 0.25,
                "{x} {y}: {distance} {wanted}"
            );
        }
    }

    #[test]
    fn a_picture_has_as_many_bytes_as_pixels() {
        assert_eq!(Bitmap::new(2, 2, vec![0; 3]), None);
        assert_eq!(Bitmap::new(usize::MAX, 2, Vec::new()), None);
        let small = Bitmap::new(2, 1, vec![7, 9]).unwrap();
        let large = small.upscaled(2);
        assert_eq!(large.data(), [7, 7, 9, 9, 7, 7, 9, 9]);
        assert_eq!(
            (small.get(1, 0), small.get(2, 0), small.get(0, 1)),
            (9, 0, 0)
        );
        assert_eq!(small.upscaled(0), small);
    }
}
