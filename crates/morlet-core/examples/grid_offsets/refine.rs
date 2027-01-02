//! Development control for #791. See evaluation/alignment_refinement/PROTOCOL.md.
use super::{
    best, build, decode, distance, encode, envelope, hit, lags, signal, trace, Match, PLACEMENTS,
    TARGET, W,
};
use std::collections::{BTreeMap, BTreeSet};

const COARSE: usize = 2048;
const FINE: usize = 512;
const BUDGETS: [usize; 4] = [1, 2, 5, 12];
const SELECTORS: [f64; 2] = [0.075, 0.15];
type Start = (usize, usize);

// The input contains only eligible, ranked coarse starts. The evaluation label and
// aligned start are unavailable here. Propose only complete, off-grid windows.
fn neighbors(ranked: &[Match], budget: usize, lengths: &[usize]) -> BTreeSet<Start> {
    let mut extra = BTreeSet::new();
    for &(_, id, start) in ranked.iter().take(budget) {
        for delta in [-1024, -512, 512, 1024] {
            if let Some(at) = start.checked_add_signed(delta) {
                if at + W <= lengths[id] && !at.is_multiple_of(COARSE) {
                    extra.insert((id, at));
                }
            }
        }
    }
    extra
}

#[derive(Clone, Copy, Default)]
struct Counts {
    coarse: usize,
    hits: usize,
    gained: usize,
    lost: usize,
    dense: usize,
    same: usize,
    dense_lost: usize,
    dense_miss_hit: usize,
    near: usize,
    extra: usize,
}

impl Counts {
    fn record(
        &mut self,
        mid: usize,
        base: Match,
        winner: Match,
        dense: Match,
        extra: &BTreeSet<Start>,
    ) {
        let start = mid - W / 2;
        let near = |at: usize| at.abs_diff(start) <= 300;
        let found = hit(winner, mid);
        self.coarse += usize::from(hit(base, mid));
        self.hits += usize::from(found);
        self.gained += usize::from(found && !hit(base, mid));
        self.lost += usize::from(!found && hit(base, mid));
        self.dense += usize::from(hit(dense, mid));
        self.same += usize::from(winner == dense);
        self.dense_lost += usize::from(!found && hit(dense, mid));
        self.dense_miss_hit += usize::from(found && !hit(dense, mid));
        self.near += usize::from(
            (0..=W).step_by(COARSE).any(near)
                || extra.iter().any(|&(id, at)| id == TARGET && near(at)),
        );
        self.extra += extra.len();
    }
}

fn sweep(impact: bool, duration: usize) {
    let q = envelope(&signal(impact, duration, 1)[W..2 * W]).unwrap();
    let negatives = [
        (signal(impact, duration / 2, 2), 4096),
        (signal(impact, 3 * duration / 2, 3), 4275),
        (signal(!impact, duration, 4), 3801),
    ];
    let target = signal(impact, duration, 5);
    let lag = lags(&q, SELECTORS[0]);
    let mut counts = [[Counts::default(); 4]; 2];
    for p in 0..PLACEMENTS {
        let mid = W + p;
        let mut traces: Vec<_> = negatives
            .iter()
            .map(|(x, center)| trace(x, *center))
            .collect();
        traces.push(trace(&target, mid));
        let lengths: Vec<_> = traces.iter().map(|x| x.len()).collect();
        let gallery = |stride| {
            traces
                .iter()
                .enumerate()
                .flat_map(|(id, x)| build(x, id, stride))
                .collect::<Vec<_>>()
        };
        let coarse = gallery(COARSE);
        let base = best(&q, coarse.iter(), lag);
        let dense = best(&q, gallery(FINE).iter(), lag);
        // Share only the scores of identical raw slices across settings for this placement.
        // Each setting is charged for all distinct additional starts that it requested.
        let mut cache = BTreeMap::new();
        for (i, fraction) in SELECTORS.into_iter().enumerate() {
            let mut ranked: Vec<_> = coarse
                .iter()
                .map(|w| {
                    let score =
                        distance(&q, &decode(&w.bytes).unwrap(), lags(&q, fraction)).unwrap();
                    (score, w.recording, w.start)
                })
                .collect();
            ranked.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for (j, budget) in BUDGETS.into_iter().enumerate() {
                let extra = neighbors(&ranked, budget, &lengths);
                let mut winner = base;
                for &(id, at) in &extra {
                    let score = *cache.entry((id, at)).or_insert_with(|| {
                        let bytes = encode(&traces[id][at..at + W]).unwrap();
                        distance(&q, &decode(&bytes).unwrap(), lag).unwrap()
                    });
                    if (score, id, at) < winner {
                        winner = (score, id, at);
                    }
                }
                if budget == coarse.len() {
                    assert_eq!(extra.len(), 24);
                    assert_eq!(winner, dense);
                }
                counts[i][j].record(mid, base, winner, dense, &extra);
            }
        }
    }
    let family = if impact { "impact" } else { "chirp" };
    for (i, f) in SELECTORS.into_iter().enumerate() {
        for (j, k) in BUDGETS.into_iter().enumerate() {
            let c = counts[i][j];
            println!(
                "{family},{duration},{f},{k},{},{},{},{},{},{},{},{},{},{},{}",
                c.coarse,
                c.hits,
                c.gained,
                c.lost,
                c.dense,
                c.same,
                c.dense_lost,
                c.dense_miss_hit,
                c.near,
                c.extra,
                c.extra as u64 * W as u64 * 8
            );
        }
    }
}

pub(super) fn run() {
    println!("family,duration,selector,budget,coarse_hits,hits,gained,lost,dense_hits,same_winner,dense_hits_lost,dense_miss_hit,near,extra_windows,raw_bytes");
    for impact in [true, false] {
        for duration in [128, 512, 1536] {
            sweep(impact, duration);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_edges_and_shared_midpoints() {
        let ranked = [(0.1, 0, 0), (0.2, 0, COARSE), (0.3, 0, W)];
        let extra = neighbors(&ranked, 3, &[2 * W]);
        let expected = [512, 1024, 1536, 2560, 3072, 3584].map(|at| (0, at));
        assert_eq!(extra, BTreeSet::from(expected));
    }

    #[test]
    fn budget_is_per_window_and_deduplication_is_per_recording() {
        let ranked = [(0.1, 1, 0), (0.2, 0, 0), (0.3, 1, COARSE)];
        let lengths = [2 * W, 2 * W];
        assert!(neighbors(&ranked, 0, &lengths).is_empty());
        assert_eq!(
            neighbors(&ranked, 1, &lengths),
            BTreeSet::from([(1, 512), (1, 1024)])
        );
        assert_eq!(neighbors(&ranked, 2, &lengths).len(), 4);
        assert_eq!(neighbors(&ranked, 3, &lengths).len(), 7);
    }

    #[test]
    fn extra_distractors_can_displace_a_coarse_hit() {
        let mut counts = Counts::default();
        let base = (0.2, TARGET, COARSE);
        let distractor = (0.1, 0, FINE);
        counts.record(
            W,
            base,
            distractor,
            distractor,
            &BTreeSet::from([(0, FINE)]),
        );
        assert_eq!(
            (counts.lost, counts.hits, counts.same, counts.near),
            (1, 0, 1, 1)
        );
    }
}
