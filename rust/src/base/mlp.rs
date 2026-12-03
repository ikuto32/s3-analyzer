//! A small two-layer perceptron (inputs -> ReLU hidden layer -> softmax), trained by plain SGD on
//! cross-entropy. The glyph reader uses one per field as a second opinion on which character a
//! cut-out glyph is: the templates find where the glyphs are, this tells look-alikes apart (1 and
//! 7, 3 and 8, 5 and 6), which a blurred mean template does not.
//!
//! Pure Rust and small (a few tens of thousands of weights): it runs in the browser build too.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mlp {
    pub n_in: usize,
    pub n_hidden: usize,
    pub n_out: usize,
    /// n_hidden x n_in, row-major
    pub w1: Vec<f32>,
    pub b1: Vec<f32>,
    /// n_out x n_hidden, row-major
    pub w2: Vec<f32>,
    pub b2: Vec<f32>,
    /// `w1` and `w2` by input (n_in x n_hidden and n_hidden x n_out, row-major), for reading
    /// (`prepare`): the units' sums are then taken side by side
    #[serde(skip)]
    w1t: Vec<f32>,
    #[serde(skip)]
    w2t: Vec<f32>,
}

/// xorshift64*: deterministic training without a dependency.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in [0, 1).
    pub fn uniform(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Uniform integer in 0..n.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }

    /// Standard normal (Box-Muller).
    pub fn normal(&mut self) -> f32 {
        let u1 = self.uniform().max(1e-7);
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
    }
}

impl Mlp {
    /// He-initialised weights for the ReLU layer, Xavier for the output layer.
    pub fn new(n_in: usize, n_hidden: usize, n_out: usize, seed: u64) -> Mlp {
        let mut rng = Rng::new(seed);
        let s1 = (2.0 / n_in as f32).sqrt();
        let s2 = (1.0 / n_hidden as f32).sqrt();
        Mlp {
            n_in,
            n_hidden,
            n_out,
            w1: (0..n_hidden * n_in).map(|_| rng.normal() * s1).collect(),
            b1: vec![0.0; n_hidden],
            w2: (0..n_out * n_hidden).map(|_| rng.normal() * s2).collect(),
            b2: vec![0.0; n_out],
            w1t: Vec::new(),
            w2t: Vec::new(),
        }
    }

    /// Ready for reading (after loading; not while training, which changes the weights): the
    /// weights also kept by input, so `probs` takes several units' sums side by side.
    pub fn prepare(&mut self) {
        let transpose = |w: &[f32], rows: usize, cols: usize| -> Vec<f32> {
            let mut t = vec![0f32; rows * cols];
            for r in 0..rows {
                for c in 0..cols {
                    t[c * rows + r] = w[r * cols + c];
                }
            }
            t
        };
        if self.w1.len() == self.n_hidden * self.n_in && self.w2.len() == self.n_out * self.n_hidden {
            self.w1t = transpose(&self.w1, self.n_hidden, self.n_in);
            self.w2t = transpose(&self.w2, self.n_out, self.n_hidden);
        }
    }

    /// `y[o] = b[o] + sum over i of w[o][i] * x[i]` for every output `o`, from the weights kept by
    /// input (`wt`: n_in x n_out): sixteen, then four outputs side by side, each summed over `i` in
    /// order from its bias, as `forward` sums one output (the same value, bit for bit).
    fn layer(wt: &[f32], b: &[f32], x: &[f32], n_out: usize, y: &mut Vec<f32>) {
        use crate::lanes::F4;
        y.clear();
        y.extend_from_slice(&b[..n_out]);
        let mut o = 0;
        while o + 16 <= n_out {
            let mut acc = [F4::load(&b[o..]), F4::load(&b[o + 4..]), F4::load(&b[o + 8..]), F4::load(&b[o + 12..])];
            for (i, &v) in x.iter().enumerate() {
                let v = F4::splat(v);
                let w = &wt[i * n_out + o..i * n_out + o + 16];
                for (k, a) in acc.iter_mut().enumerate() {
                    *a = a.add(F4::load(&w[k * 4..]).mul(v));
                }
            }
            for (k, a) in acc.iter().enumerate() {
                y[o + k * 4..o + k * 4 + 4].copy_from_slice(&a.to_array());
            }
            o += 16;
        }
        while o + 4 <= n_out {
            let mut a = F4::load(&b[o..]);
            for (i, &v) in x.iter().enumerate() {
                a = a.add(F4::load(&wt[i * n_out + o..]).mul(F4::splat(v)));
            }
            y[o..o + 4].copy_from_slice(&a.to_array());
            o += 4;
        }
        for oo in o..n_out {
            let mut a = b[oo];
            for (i, &v) in x.iter().enumerate() {
                a += wt[i * n_out + oo] * v;
            }
            y[oo] = a;
        }
    }

    /// Hidden activations and output probabilities for input `x`.
    pub fn forward(&self, x: &[f32], hidden: &mut Vec<f32>, out: &mut Vec<f32>) {
        debug_assert_eq!(x.len(), self.n_in);
        hidden.clear();
        for h in 0..self.n_hidden {
            let row = &self.w1[h * self.n_in..(h + 1) * self.n_in];
            let mut a = self.b1[h];
            for (w, v) in row.iter().zip(x) {
                a += w * v;
            }
            hidden.push(a.max(0.0));
        }
        out.clear();
        for o in 0..self.n_out {
            let row = &self.w2[o * self.n_hidden..(o + 1) * self.n_hidden];
            let mut a = self.b2[o];
            for (w, v) in row.iter().zip(hidden.iter()) {
                a += w * v;
            }
            out.push(a);
        }
        softmax(out);
    }

    /// Output probabilities for input `x`.
    pub fn probs(&self, x: &[f32]) -> Vec<f32> {
        let mut h = Vec::with_capacity(self.n_hidden);
        let mut o = Vec::with_capacity(self.n_out);
        if self.w1t.len() == self.n_in * self.n_hidden && self.w2t.len() == self.n_hidden * self.n_out && x.len() == self.n_in {
            // (`forward`'s sums, units side by side)
            Mlp::layer(&self.w1t, &self.b1, x, self.n_hidden, &mut h);
            h.iter_mut().for_each(|a| *a = a.max(0.0));
            Mlp::layer(&self.w2t, &self.b2, &h, self.n_out, &mut o);
            softmax(&mut o);
        } else {
            self.forward(x, &mut h, &mut o);
        }
        o
    }

    /// Online SGD on cross-entropy: `n` samples, `fetch(i, rng)` gives sample i's (possibly
    /// augmented) input and label. The learning rate falls linearly to a tenth over the epochs.
    /// Returns the training accuracy of the last epoch.
    pub fn train(&mut self, n: usize, epochs: usize, lr0: f32, seed: u64, mut fetch: impl FnMut(usize, &mut Rng) -> (Vec<f32>, usize)) -> f32 {
        let mut rng = Rng::new(seed ^ 0x5EED);
        let mut order: Vec<usize> = (0..n).collect();
        let mut hidden = Vec::with_capacity(self.n_hidden);
        let mut out = Vec::with_capacity(self.n_out);
        let mut dh = vec![0f32; self.n_hidden];
        let mut acc = 0.0;
        let decay = 1e-5f32;
        for ep in 0..epochs {
            // Fisher-Yates shuffle
            for i in (1..n).rev() {
                let j = rng.below(i + 1);
                order.swap(i, j);
            }
            let lr = lr0 * (1.0 - 0.9 * ep as f32 / epochs.max(1) as f32);
            let mut right = 0usize;
            for &i in &order {
                let (x, y) = fetch(i, &mut rng);
                self.forward(&x, &mut hidden, &mut out);
                let pred = (0..self.n_out).max_by(|&a, &b| out[a].partial_cmp(&out[b]).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(0);
                if pred == y {
                    right += 1;
                }
                // d loss / d logits = p - onehot
                out[y] -= 1.0;
                dh.iter_mut().for_each(|v| *v = 0.0);
                for o in 0..self.n_out {
                    let g = out[o];
                    if g == 0.0 {
                        continue;
                    }
                    let row = &mut self.w2[o * self.n_hidden..(o + 1) * self.n_hidden];
                    for h in 0..self.n_hidden {
                        dh[h] += row[h] * g;
                        row[h] -= lr * (g * hidden[h] + decay * row[h]);
                    }
                    self.b2[o] -= lr * g;
                }
                for h in 0..self.n_hidden {
                    if hidden[h] <= 0.0 {
                        continue;
                    }
                    let g = dh[h];
                    let row = &mut self.w1[h * self.n_in..(h + 1) * self.n_in];
                    for (w, v) in row.iter_mut().zip(x.iter()) {
                        *w -= lr * (g * v + decay * *w);
                    }
                    self.b1[h] -= lr * g;
                }
            }
            acc = right as f32 / n.max(1) as f32;
        }
        acc
    }
}

/// Scores to probabilities, in place.
fn softmax(out: &mut [f32]) {
    let mx = out.iter().cloned().fold(f32::MIN, f32::max);
    let mut sum = 0.0;
    for v in out.iter_mut() {
        *v = (*v - mx).exp();
        sum += *v;
    }
    for v in out.iter_mut() {
        *v /= sum;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two noisy blobs in 8 dimensions: separable, so training reaches (almost) all right.
    #[test]
    fn learns_a_separable_problem() {
        let mut rng = Rng::new(7);
        let data: Vec<(Vec<f32>, usize)> = (0..400)
            .map(|i| {
                let y = i % 2;
                let x: Vec<f32> = (0..8).map(|d| if (d < 4) == (y == 0) { 1.0 } else { -1.0 } + 0.3 * rng.normal()).collect();
                (x, y)
            })
            .collect();
        let mut m = Mlp::new(8, 6, 2, 1);
        let acc = m.train(data.len(), 10, 0.05, 3, |i, _| data[i].clone());
        assert!(acc > 0.97, "training accuracy {acc}");
        let p = m.probs(&[1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0, -1.0]);
        assert!(p[0] > 0.9, "{p:?}");
    }

    /// Reading with the weights kept by input (`prepare`) gives what `forward` gives, bit for bit
    /// (sixteen, four and single units side by side).
    #[test]
    fn prepared_probs_are_forwards() {
        for (n_in, n_hidden, n_out) in [(928, 64, 11), (37, 21, 37), (5, 3, 2)] {
            let mut m = Mlp::new(n_in, n_hidden, n_out, 5);
            let mut rng = Rng::new(9);
            m.b1.iter_mut().for_each(|b| *b = rng.normal() * 0.1);
            m.b2.iter_mut().for_each(|b| *b = rng.normal() * 0.1);
            let x: Vec<f32> = (0..n_in).map(|_| rng.normal()).collect();
            let plain = m.probs(&x);
            m.prepare();
            let fast = m.probs(&x);
            let bits = |v: &[f32]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&plain), bits(&fast), "{n_in}x{n_hidden}x{n_out}");
        }
    }
}
