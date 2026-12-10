//! PLAN.md T3–T4: the largest unit of work one worker owns, bounded from
//! degree sequences along a plan's expansion levels.
//!
//! A plan expands levels `1..=L` below a unit's root frames. Level `ℓ`
//! expands relation `A_ℓ` under the key `U_ℓ` the frame binds. The work of a
//! unit is the rows its levels produce: `w(φ) = Σ_{r ∈ A_ℓ[U_ℓ(φ)]} (1 + w(φ·r))`.
//! Launch time is at least the largest such unit (Graham), whatever the total.
//!
//! The bound reads no rows. Per level it takes the degree sequence of `A_ℓ`
//! on `U_ℓ` and the multiplicity `μ_ℓ`: how many children of one frame can
//! share one key into the next level. Worst-case alignment (the
//! degree-sequence bound's rearrangement) sends every frame's children to
//! the heaviest next keys, at most `μ_ℓ` to each:
//!
//! `φ_L(d) = d`, `φ_ℓ(d) = d + μ_ℓ · B_{ℓ+1}(d / μ_ℓ)`,
//!
//! where `B_{ℓ+1}` is the prefix sum of the sequence `φ_{ℓ+1}(D_{ℓ+1}(j))`,
//! interpolated linearly between integers. Each `φ` is concave and
//! nondecreasing, so a light tail of `n` values of total mass `m`, each at most
//! `τ`, maps to at most `n` values of mass `n · φ(m / n)`, each at most `φ(τ)`
//! (Jensen): a compressed sequence stays a valid upper bound.

/// A nonincreasing degree sequence: `heavy` exactly, largest first, then
/// `light.count` values, each at most `light.max`, summing to at most
/// `light.mass`. `light.max` never exceeds the last heavy value.
#[derive(Clone, Debug, PartialEq)]
pub struct Sequence {
    pub heavy: Vec<f64>,
    pub light: Light,
}

/// The values of a sequence after its heavy prefix.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Light { pub count: f64, pub max: f64, pub mass: f64 }

impl Sequence {
    /// A sequence held exactly.
    pub fn exact(mut values: Vec<f64>) -> Self {
        values.sort_by(|a, b| b.total_cmp(a));
        Self { heavy: values, light: Light::default() }
    }
    /// The largest value, 0 for an empty sequence.
    pub fn top(&self) -> f64 {
        self.heavy.first().copied().unwrap_or(if self.light.count > 0.0 { self.light.max } else { 0.0 })
    }
    /// The values the sequence holds.
    pub fn count(&self) -> f64 { self.heavy.len() as f64 + self.light.count }
    /// Its sum.
    pub fn total(&self) -> f64 { self.heavy.iter().sum::<f64>() + self.light.mass }
    /// An upper bound on the sum of its `x` largest values, `x` real:
    /// between integers the next value is taken in part. Concave in `x`.
    pub fn prefix(&self, x: f64) -> f64 {
        if x <= 0.0 { return 0.0; }
        let mut sum = 0.0;
        let whole = x.floor();
        let taken = (whole as usize).min(self.heavy.len());
        sum += self.heavy[..taken].iter().sum::<f64>();
        if taken < self.heavy.len() {
            return sum + (x - whole) * self.heavy[taken];
        }
        let light = (x - self.heavy.len() as f64).min(self.light.count);
        sum + (light * self.light.max).min(self.light.mass)
    }
    /// The sequence of `f(d)` for its values `d`, for a concave
    /// nondecreasing `f` with `f(0) = 0`: heavy values exactly, the light
    /// tail bounded by Jensen.
    fn map(&self, f: impl Fn(f64) -> f64) -> Self {
        let heavy = self.heavy.iter().map(|&d| f(d)).collect();
        let light = if self.light.count > 0.0 {
            Light { count: self.light.count, max: f(self.light.max), mass: self.light.count * f(self.light.mass / self.light.count) }
        } else {
            Light::default()
        };
        Self { heavy, light }
    }
}

/// One expansion level of a plan: the degree sequence of its relation on the
/// key it is read by, and how many children of one frame may share one key
/// of the next level (`f64::INFINITY` when unknown; ignored at the last level).
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub degrees: Sequence,
    pub multiplicity: f64,
}

/// The work below `frames` frames that enter `levels`, of which at most
/// `multiplicity` share one key of the first level: the worst-case
/// alignment above. With one frame this bounds the work of one unit; with
/// all of a launch's frames it bounds the launch's total work.
pub fn cascade(levels: &[Level], frames: f64, multiplicity: f64) -> f64 { bound(levels, frames, multiplicity, true) }

/// The rows the last of `levels` produces below `frames` frames: the
/// frontier a cut after it writes.
pub fn frontier(levels: &[Level], frames: f64, multiplicity: f64) -> f64 { bound(levels, frames, multiplicity, false) }

/// `every`: count the rows of every level, else of the last only. Either
/// way each `φ` stays concave and nondecreasing with `φ(0) = 0`.
fn bound(levels: &[Level], frames: f64, multiplicity: f64, every: bool) -> f64 {
    // `below` is φ_ℓ applied to level ℓ's degrees, from the last level up.
    let mut below: Option<Sequence> = None;
    for level in levels.iter().rev() {
        below = Some(match &below {
            None => level.degrees.clone(),
            Some(next) => level.degrees.map(|d| (if every { d } else { 0.0 }) + spread(next, d, level.multiplicity)),
        });
    }
    below.map_or(0.0, |first| spread(&first, frames, multiplicity))
}

/// The most `n` items can weigh when each takes a value of `sequence` and
/// at most `multiplicity` take the same one: `μ · B(n / μ)`.
fn spread(sequence: &Sequence, n: f64, multiplicity: f64) -> f64 {
    if n <= 0.0 { return 0.0; }
    let multiplicity = multiplicity.max(1.0).min(n.max(1.0));
    multiplicity * sequence.prefix(n / multiplicity)
}

/// Compress an exact nonincreasing sequence to its `keep` largest values and
/// a light tail: what a statistic of bounded size holds.
pub fn compress(sequence: &Sequence, keep: usize) -> Sequence {
    if sequence.heavy.len() <= keep { return sequence.clone(); }
    let tail = &sequence.heavy[keep..];
    let light = Light {
        count: tail.len() as f64 + sequence.light.count,
        max: tail[0],
        mass: tail.iter().sum::<f64>() + sequence.light.mass,
    };
    Sequence { heavy: sequence.heavy[..keep].to_vec(), light }
}

/// The root of a launch: all its frames (delta rows), the frames one root
/// tile holds, and how many frames may share one key of the first level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Root { pub frames: f64, pub per_unit: f64, pub multiplicity: f64 }

/// PLAN.md T5.1: what a cut costs on a target, in rows of work. A cut
/// before level `ℓ` ends a phase: the frames entering `ℓ` are written,
/// re-divided by weight over the workers, and their ranges at `ℓ` sliced by
/// rows. `capacity` is the most frames a cut may hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Machine { pub workers: f64, pub phase: f64, pub per_frame: f64, pub capacity: f64 }

/// Where to cut one plan's levels, and what it then costs beyond `W / G`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cuts {
    /// The levels a phase starts at, ascending; empty for one phase.
    pub at: Vec<usize>,
    /// The sum over phases of the largest unit of each (Graham's `s` term).
    pub makespan: f64,
    /// Phases and frontier traffic the cuts add.
    pub overhead: f64,
}
impl Cuts {
    pub fn cost(&self) -> f64 { self.makespan + self.overhead }
}

/// The cuts that minimize `Σ_phase s_phase + Σ_cut (phase + per_frame · frontier / workers)`
/// over the levels of one plan: a DP over where each phase starts.
///
/// The first phase's unit is a root tile. A later phase starting at `a`
/// divides the rows of level `a` by weight, so its unit is one such row and
/// everything below it up to the next cut.
pub fn cut(levels: &[Level], root: Root, machine: Machine) -> Cuts {
    let count = levels.len();
    let unit = |start: usize, end: usize| match start {
        0 => cascade(&levels[..end], root.per_unit, root.multiplicity),
        _ => 1.0 + cascade(&levels[start + 1..end], 1.0, 1.0),
    };
    // best[end]: the cheapest phases covering levels `..end`, each ending at a cut or the last level.
    let mut best: Vec<Option<(f64, f64, Vec<usize>)>> = vec![None; count + 1];
    best[0] = Some((0.0, 0.0, Vec::new()));
    for end in 1..=count {
        for start in 0..end {
            let Some((makespan, overhead, at)) = best[start].clone() else { continue };
            let mut overhead = overhead;
            if start > 0 {
                let frames = frontier(&levels[..start], root.frames, root.multiplicity);
                if frames > machine.capacity { continue; }
                overhead += machine.phase + machine.per_frame * frames / machine.workers.max(1.0);
            }
            let makespan = makespan + unit(start, end);
            if best[end].as_ref().is_some_and(|held| held.0 + held.1 <= makespan + overhead) { continue; }
            let mut at = at;
            if start > 0 { at.push(start); }
            best[end] = Some((makespan, overhead, at));
        }
    }
    let (makespan, overhead, at) = best[count].clone().expect("one phase always fits");
    Cuts { at, makespan, overhead }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use super::*;

    /// xorshift64*: deterministic, no dependency.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12; self.0 ^= self.0 << 25; self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }
        fn below(&mut self, n: u64) -> u64 { self.next() % n.max(1) }
        /// Skewed: small values far more often than large ones.
        fn skewed(&mut self, n: u64) -> u64 { let a = self.below(n); self.below(a + 1) }
    }

    /// A chain plan over bags: level ℓ's rows are (key, next key) pairs; a
    /// child's frame enters level ℓ+1 under its next key.
    struct Chain { levels: Vec<Vec<(u64, u64)>> }
    impl Chain {
        fn random(rng: &mut Rng) -> Self {
            let depth = 1 + rng.below(4) as usize;
            let levels = (0..depth).map(|_| {
                let (rows, keys, next) = (1 + rng.below(80), 1 + rng.below(16), 1 + rng.below(16));
                (0..rows).map(|_| (rng.skewed(keys), rng.skewed(next))).collect()
            }).collect();
            Self { levels }
        }
        fn work(&self, level: usize, key: u64, memo: &mut HashMap<(usize, u64), f64>) -> f64 {
            if level == self.levels.len() { return 0.0; }
            if let Some(known) = memo.get(&(level, key)) { return *known; }
            let work = self.levels[level].iter().filter(|(held, _)| *held == key).map(|(_, next)| 1.0 + self.work(level + 1, *next, memo)).sum();
            memo.insert((level, key), work);
            work
        }
        /// The rows level `last` produces below a frame entering `level` under `key`.
        fn reach(&self, last: usize, level: usize, key: u64, memo: &mut HashMap<(usize, u64), f64>) -> f64 {
            if let Some(known) = memo.get(&(level, key)) { return *known; }
            let rows = self.levels[level].iter().filter(|(held, _)| *held == key)
                .map(|(_, next)| if level == last { 1.0 } else { self.reach(last, level + 1, *next, memo) }).sum();
            memo.insert((level, key), rows);
            rows
        }
        /// The statistics the bound reads: degree sequences on the key and
        /// the largest multiplicity of a (key, next key) pair.
        fn statistics(&self) -> Vec<Level> {
            self.levels.iter().map(|rows| {
                let mut degrees: HashMap<u64, f64> = HashMap::new();
                let mut pairs: HashMap<(u64, u64), f64> = HashMap::new();
                for &(key, next) in rows {
                    *degrees.entry(key).or_default() += 1.0;
                    *pairs.entry((key, next)).or_default() += 1.0;
                }
                Level { degrees: Sequence::exact(degrees.into_values().collect()), multiplicity: pairs.into_values().fold(1.0, f64::max) }
            }).collect()
        }
    }

    #[test]
    fn the_cascade_bounds_every_unit_and_the_total() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let mut tight = 0;
        // Bounds are floats: allow rounding, never a shortfall of a row.
        let covers = |bound: f64, exact: f64| bound * (1.0 + 1e-9) >= exact;
        for _ in 0..20_000 {
            let chain = Chain::random(&mut rng);
            let mut memo = HashMap::new();
            let keys: Vec<u64> = (0..16).collect();
            let units: Vec<f64> = keys.iter().map(|&key| chain.work(0, key, &mut memo)).collect();
            let largest = units.iter().copied().fold(0.0, f64::max);
            let levels = chain.statistics();
            let bound = cascade(&levels, 1.0, 1.0);
            assert!(covers(bound, largest), "unit bound {bound} below the largest unit {largest}");
            if (bound - largest).abs() < 1e-6 { tight += 1; }
            // Roots: a bag of keys into the first level.
            let roots: Vec<u64> = (0..1 + rng.below(40)).map(|_| rng.skewed(16)).collect();
            let total: f64 = roots.iter().map(|&key| chain.work(0, key, &mut memo)).sum();
            let mut shared: HashMap<u64, f64> = HashMap::new();
            for &key in &roots { *shared.entry(key).or_default() += 1.0; }
            let multiplicity = shared.into_values().fold(1.0, f64::max);
            let bound = cascade(&levels, roots.len() as f64, multiplicity);
            assert!(covers(bound, total), "total bound {bound} below the total {total}");
            // A compressed statistic still bounds both.
            let compressed: Vec<Level> = levels.iter().map(|level| Level { degrees: compress(&level.degrees, rng.below(4) as usize), ..level.clone() }).collect();
            assert!(covers(cascade(&compressed, 1.0, 1.0), largest));
            assert!(covers(cascade(&compressed, roots.len() as f64, multiplicity), total));
            // The frontier after every prefix of the levels.
            for depth in 1..=levels.len() {
                let mut memo = HashMap::new();
                let rows: f64 = roots.iter().map(|&key| chain.reach(depth - 1, 0, key, &mut memo)).sum();
                assert!(covers(frontier(&levels[..depth], roots.len() as f64, multiplicity), rows));
                assert!(covers(frontier(&compressed[..depth], roots.len() as f64, multiplicity), rows));
            }
        }
        // Single-level chains are exact; the bound is not vacuous.
        assert!(tight > 2_000, "only {tight} exact bounds");
    }

    #[test]
    fn one_level_is_its_largest_degree() {
        let level = Level { degrees: Sequence::exact(vec![3.0, 7.0, 1.0]), multiplicity: 1.0 };
        assert_eq!(cascade(std::slice::from_ref(&level), 1.0, 1.0), 7.0);
        assert_eq!(cascade(std::slice::from_ref(&level), 2.0, 1.0), 10.0);
        // Two frames on one key meet the heaviest key twice.
        assert_eq!(cascade(std::slice::from_ref(&level), 2.0, 2.0), 14.0);
    }

    #[test]
    fn a_medium_fanout_over_medium_ranges_is_heavy() {
        // AssignLocal@2's shape: no single degree is extreme, the product is.
        let children = Level { degrees: Sequence::exact(vec![60.0; 1].into_iter().chain(vec![4.0; 1000]).collect()), multiplicity: 1.0 };
        let ranges = Level { degrees: Sequence::exact(vec![2_000.0; 60].into_iter().chain(vec![10.0; 5000]).collect()), multiplicity: 1.0 };
        assert_eq!(cascade(&[children, ranges], 1.0, 1.0), 60.0 + 60.0 * 2_000.0);
    }

    fn sequence(values: &[(f64, usize)]) -> Sequence {
        Sequence::exact(values.iter().flat_map(|&(value, count)| std::iter::repeat_n(value, count)).collect())
    }
    const GPU: Machine = Machine { workers: 284.0, phase: 1_000.0, per_frame: 1.0, capacity: 1e9 };

    #[test]
    fn a_hub_below_the_delta_is_cut_where_it_fans_out() {
        // One key with 50 children, each with a 2,000-row range: the work of
        // one root tile, which a phase per level divides.
        let children = Level { degrees: sequence(&[(50.0, 1), (1.0, 999)]), multiplicity: 1.0 };
        let ranges = Level { degrees: sequence(&[(2_000.0, 50), (2.0, 5_000)]), multiplicity: 1.0 };
        let root = Root { frames: 1_000.0, per_unit: 4.0, multiplicity: 1.0 };
        let levels = [children, ranges];
        let whole = cascade(&levels, root.per_unit, root.multiplicity);
        let cuts = cut(&levels, root, GPU);
        assert_eq!(cuts.at, vec![1]);
        assert!(cuts.cost() < whole / 100.0, "{cuts:?} against one phase of {whole}");
        // A cut whose frontier does not fit is not taken.
        assert!(cut(&levels, root, Machine { capacity: 10.0, ..GPU }).at.is_empty());
    }

    #[test]
    fn uniform_levels_stay_one_phase() {
        let level = Level { degrees: sequence(&[(2.0, 1_000)]), multiplicity: 1.0 };
        let root = Root { frames: 10_000.0, per_unit: 4.0, multiplicity: 1.0 };
        let cuts = cut(&[level.clone(), level.clone(), level], root, GPU);
        assert!(cuts.at.is_empty());
        assert_eq!(cuts.makespan, 4.0 * (2.0 + 2.0 * (2.0 + 2.0 * 2.0)));
    }

    #[test]
    fn prefix_interpolates_and_caps() {
        let sequence = Sequence { heavy: vec![10.0, 6.0], light: Light { count: 4.0, max: 5.0, mass: 8.0 } };
        assert_eq!(sequence.prefix(1.5), 13.0);
        assert_eq!(sequence.prefix(3.0), 21.0);
        assert_eq!(sequence.prefix(100.0), 24.0);
    }
}
