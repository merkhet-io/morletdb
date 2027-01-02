//! Compare the checked-in reference and the current scorer. See RESULTS.md.
#[path = "../../crates/morlet-core/src/compare.rs"]
mod new;
#[path = "original.rs"]
mod old;

use std::hint::black_box;
use std::time::Instant;

fn main() {
    let query = [1.01, 2., 1., 2., 2., 1., 1., 1.6];
    let mut unit = [None; 8];
    for j in [0, 2, 6, 7] {
        unit[j] = Some(1.);
    }
    let spread = [Some(0.1); 8];
    for n in [200, 1000, 2000] {
        let data: Vec<[f64; 8]> = (0..n)
            .map(|i| std::array::from_fn(|j| 1. + 0.3 * ((8 * i + j) as f64 * 0.721).sin()))
            .collect();
        let rows: Vec<&[f64]> = data.iter().map(|r| r.as_slice()).collect();
        let run = |before: bool| {
            let history = black_box(&rows);
            if before {
                // Both old SQL helpers computed all three fields, even when SQL read only the score.
                let one = |s: &[_]| {
                    let d = old::calibrated_deviations(&query, history, s, &[]);
                    let m = old::score(&query, history, s, &[]);
                    let q = old::score_quantile(&query, history, s, &[]);
                    black_box((d, m, q))
                };
                let (d, m, q) = one(&unit);
                (d, m, q, one(&spread).1)
            } else {
                let plain = new::summary(&query, history, &unit, &[], true);
                let scaled = new::summary(&query, history, &spread, &[], false);
                (plain.deviations, plain.score, plain.quantile, scaled.score)
            }
        };
        let expected = run(true);
        assert_eq!(expected, run(false));
        let mut times = [[0; 5]; 2];
        for i in 0..5 {
            for j in [i % 2, 1 - i % 2] {
                let start = Instant::now();
                let result = black_box(run(j == 0));
                times[j][i] = start.elapsed().as_nanos();
                assert_eq!(result, expected);
            }
        }
        for t in &mut times {
            t.sort();
        }
        println!("{n} rows, median ns {} -> {}", times[0][2], times[1][2]);
    }
}
