//! What every bench here is timed with. `criterion` would bring a tree of dependencies for a mean and a
//! spread, and those are a page of `std`.
//!
//! It prints rows of a Markdown table, so that every number in the README is one that a run printed.

use std::hint::black_box;
use std::time::{Duration, Instant};

/// Long enough that reading the clock does not count, and short enough that some samples are not interrupted.
const SAMPLE: Duration = Duration::from_millis(5);
const SAMPLES: usize = 101;

/// The head of the table, with the machine and the profile that the numbers are of.
pub fn header(title: &str) {
    let cpu = std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "unknown CPU".to_owned());
    let threads = std::thread::available_parallelism().map_or(0, usize::from);
    let profile = if cfg!(debug_assertions) {
        "UNOPTIMISED, so do not quote these"
    } else {
        "bench profile (optimised)"
    };
    println!("\n## {title}\n");
    println!(
        "{cpu}, {threads} threads, {} {}, {profile}; one thread used, {SAMPLES} samples\n",
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    println!("| Case | Fastest | Median | Slowest |\n|---|---:|---:|---:|");
}

/// Times `work` and prints its row. Whatever else the machine does only adds time, so on a busy one the fastest
/// sample is the closest to what the work costs, and the median is what it was like. `per` is how many things one call does, and the row is for one of them.
pub fn case<T>(name: &str, per: usize, mut work: impl FnMut() -> T) {
    let mut sample = |calls: u32| {
        let start = Instant::now();
        for _ in 0..calls {
            black_box(work());
        }
        start.elapsed()
    };
    // Doubling until a sample is long enough also warms the caches.
    let mut calls = 1;
    while sample(calls) < SAMPLE {
        calls *= 2;
    }
    let each = |time: Duration| time.as_secs_f64() * 1e9 / f64::from(calls) / per as f64;
    let mut times: Vec<f64> = (0..SAMPLES).map(|_| each(sample(calls))).collect();
    times.sort_by(f64::total_cmp);
    let (fastest, median, slowest) = (times[0], times[SAMPLES / 2], times[SAMPLES - 1]);
    println!("| {name} | {} | {} | {} |", time(fastest), time(median), time(slowest));
}

fn time(nanos: f64) -> String {
    match nanos {
        ..1e3 => format!("{nanos:.1} ns"),
        ..1e6 => format!("{:.2} µs", nanos / 1e3),
        _ => format!("{:.2} ms", nanos / 1e6),
    }
}
