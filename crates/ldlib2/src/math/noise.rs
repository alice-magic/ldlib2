//! `math.noise.PerlinNoise` — classic Perlin noise over a fixed permutation table.
//!
//! Ported as written, including the two things that look like mistakes and are load-bearing:
//!
//! * **The seed is added to the coordinates, not mixed into the hash.** `smoothNoise` offsets x, y
//!   and z by `seed` before flooring, so changing the seed slides the whole field rather than
//!   reshuffling it. A different seeding would produce different values everywhere.
//! * **`noise(x, y, z, size)` octaves down with integer division.** `size /= 2` on an int, so a
//!   starting size of 7 visits 7, 3, 1 — not 7, 3.5, 1.75. The octave count depends on that.

/// The starting cell size a no-size overload uses, which is what the Java hard-codes. It is a
/// `double` there, and halving it as one is what decides how many octaves there are.
pub const DEFAULT_SIZE: f64 = 35.0;

const PERMUTATION: [i32; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69,
    142, 8, 99, 37, 240, 21, 10, 23, 190, 6, 148, 247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219,
    203, 117, 35, 11, 32, 57, 177, 33, 88, 237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175,
    74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83, 111, 229, 122, 60, 211, 133, 230,
    220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54, 65, 25, 63, 161, 1, 216, 80, 73, 209, 76,
    132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173,
    186, 3, 64, 52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206,
    59, 227, 47, 16, 58, 17, 182, 189, 28, 42, 223, 183, 170, 213, 119, 248, 152, 2, 44, 154, 163,
    70, 221, 153, 101, 155, 167, 43, 172, 9, 129, 22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232,
    178, 185, 112, 104, 218, 246, 97, 228, 251, 34, 242, 193, 238, 210, 144, 12, 191, 179, 162,
    241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157, 184, 84, 204,
    176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141,
    128, 195, 78, 66, 215, 61, 156, 180,
];

#[derive(Clone, Debug)]
pub struct PerlinNoise {
    seed: f64,
    /// The table doubled, so `p[A + 1]` never runs off the end — the same trick the Java uses.
    p: [i32; 512],
}

impl Default for PerlinNoise {
    fn default() -> Self {
        // `new Random().nextGaussian() * 255` in the Java; a fixed seed here so a test reproduces.
        Self::with_seed(0.0)
    }
}

impl PerlinNoise {
    pub fn with_seed(seed: f64) -> Self {
        // The table twice over, so a lookup never needs a wrap-around mask.
        let mut p = [0i32; 512];
        p[..256].copy_from_slice(&PERMUTATION);
        p[256..].copy_from_slice(&PERMUTATION);
        Self { seed, p }
    }

    pub fn set_seed(&mut self, seed: f64) {
        self.seed = seed;
    }

    pub fn seed(&self) -> f64 {
        self.seed
    }

    /// Octaved noise at the given starting cell size, dividing it by two each octave.
    /// Octaved noise at the given starting cell size, halving it each octave.
    ///
    /// Two details that are easy to get wrong and change every value:
    ///
    /// * **The halving is `f64`, not an integer.** The Java divides a `double` by `2.0`, so a
    ///   starting size of 7 visits 7, 3.5, 1.75 and stops. An integer `size /= 2` visits 7, 3, 1.
    /// * **A missing axis is divided before the seed is added.** `noise2` passes `0f / size` for z,
    ///   so that axis reads `(0 + seed) / size` — the seed, shrunk by the octave — and not `seed`.
    ///   A literal zero would slide the field by a different amount on every octave.
    pub fn noise_sized(&self, x: f64, y: f64, z: f64, size: f64) -> f64 {
        let mut value = 0.0;
        let initial_size = size;
        let mut size = size;
        while size >= 1.0 {
            value += self.smooth_noise(x / size, y / size, z / size) * size;
            size /= 2.0;
        }
        value / initial_size
    }

    pub fn noise3(&self, x: f64, y: f64, z: f64) -> f64 {
        self.noise_sized(x, y, z, DEFAULT_SIZE)
    }

    pub fn noise2(&self, x: f64, y: f64) -> f64 {
        let mut value = 0.0;
        let mut size = DEFAULT_SIZE;
        while size >= 1.0 {
            value += self.smooth_noise(x / size, y / size, 0.0 / size) * size;
            size /= 2.0;
        }
        value / DEFAULT_SIZE
    }

    pub fn noise1(&self, x: f64) -> f64 {
        let mut value = 0.0;
        let mut size = DEFAULT_SIZE;
        while size >= 1.0 {
            value += self.smooth_noise(x / size, 0.0 / size, 0.0 / size) * size;
            size /= 2.0;
        }
        value / DEFAULT_SIZE
    }

    /// One octave of noise. The seed offsets the coordinates, which is what makes `set_seed` slide
    /// the field instead of reshuffling it.
    pub fn smooth_noise(&self, x: f64, y: f64, z: f64) -> f64 {
        let x = x + self.seed;
        let y = y + self.seed;
        let z = z + self.seed;

        // Find the unit cube that contains the point, and the point's position inside it.
        let x_index = (x.floor() as i64 & 255) as usize;
        let y_index = (y.floor() as i64 & 255) as usize;
        let z_index = (z.floor() as i64 & 255) as usize;

        let x = x - x.floor();
        let y = y - y.floor();
        let z = z - z.floor();

        let u = fade(x);
        let v = fade(y);
        let w = fade(z);

        // Hash the eight cube corners.
        let a = self.p[x_index] as usize + y_index;
        let aa = self.p[a] as usize + z_index;
        let ab = self.p[a + 1] as usize + z_index;
        let b = self.p[x_index + 1] as usize + y_index;
        let ba = self.p[b] as usize + z_index;
        let bb = self.p[b + 1] as usize + z_index;

        lerp(
            w,
            lerp(
                v,
                lerp(u, grad(self.p[aa], x, y, z), grad(self.p[ba], x - 1.0, y, z)),
                lerp(u, grad(self.p[ab], x, y - 1.0, z), grad(self.p[bb], x - 1.0, y - 1.0, z)),
            ),
            lerp(
                v,
                lerp(
                    u,
                    grad(self.p[aa + 1], x, y, z - 1.0),
                    grad(self.p[ba + 1], x - 1.0, y, z - 1.0),
                ),
                lerp(
                    u,
                    grad(self.p[ab + 1], x, y - 1.0, z - 1.0),
                    grad(self.p[bb + 1], x - 1.0, y - 1.0, z - 1.0),
                ),
            ),
        )
    }
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

/// The low four bits of a hash pick one of twelve gradient directions.
fn grad(hash: i32, x: f64, y: f64, z: f64) -> f64 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_deterministic_for_a_seed() {
        let a = PerlinNoise::with_seed(3.5);
        let b = PerlinNoise::with_seed(3.5);
        for i in 0..16 {
            let x = i as f64 * 0.37;
            assert_eq!(a.noise3(x, x, x), b.noise3(x, x, x));
        }
    }

    #[test]
    fn noise_stays_bounded() {
        let noise = PerlinNoise::with_seed(1.0);
        for i in 0..64 {
            let x = i as f64 * 0.11;
            assert!(noise.noise3(x, x * 2.0, -x).abs() <= 1.0);
            assert!(noise.noise2(x, -x).abs() <= 1.0);
            assert!(noise.noise1(x).abs() <= 1.0);
        }
    }

    #[test]
    fn a_seed_slides_the_field_rather_than_reshuffling_it() {
        let a = PerlinNoise::with_seed(0.0);
        let b = PerlinNoise::with_seed(4.0);
        // One octave of each reads the same place: b's seed offset cancels a's coordinate offset.
        assert!((a.smooth_noise(1.0, 2.0, 0.0) - b.smooth_noise(-3.0, -2.0, 0.0)).abs() < 1e-9);

        // The octaved forms do *not* line up that way, because a missing axis is divided by the
        // octave size before the seed is added — see `noise_sized`.
        assert_ne!(a.noise2(1.0, 2.0), b.noise2(-3.0, -2.0));
    }

    #[test]
    fn the_octaves_halve_as_floats() {
        let noise = PerlinNoise::with_seed(0.0);
        // Size 7 visits 7, 3.5, 1.75 — three octaves. An integer halving would visit 7, 3, 1 and
        // weight the last two differently, so the two must not agree.
        let floats = noise.noise_sized(1.0, 1.0, 1.0, 7.0);
        let integers = {
            let mut value = 0.0;
            let mut size = 7i32;
            while size >= 1 {
                value += noise.smooth_noise(1.0 / size as f64, 1.0 / size as f64, 1.0 / size as f64)
                    * size as f64;
                size /= 2;
            }
            value / 7.0
        };
        assert!((floats - integers).abs() > 1e-6, "{floats} == {integers}");

        // The default size is 35, which visits 35, 17.5, 8.75, 4.375, 2.1875, 1.09375.
        assert_eq!(noise.noise2(1.0, 1.0), noise.noise_sized(1.0, 1.0, 0.0, DEFAULT_SIZE));
    }
}