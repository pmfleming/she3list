//! Opt-in synthetic workload measurements; not part of the daemon's normal build.
use std::{fmt::Write as _, time::Instant};

pub(crate) struct Measurement {
    name: &'static str,
    iterations: usize,
    median_us: f64,
    p95_us: f64,
    max_us: f64,
    allocations_per_iteration: f64,
    allocated_bytes_per_iteration: f64,
}

pub(crate) fn measure(name: &'static str, iterations: usize, mut run: impl FnMut()) -> Measurement {
    for _ in 0..20 {
        run();
    }
    let mut elapsed = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        run();
        elapsed.push(start.elapsed().as_nanos() as u64);
    }
    let allocations = allocation_counter::measure(|| {
        for _ in 0..iterations {
            run();
        }
    });
    elapsed.sort_unstable();
    Measurement {
        name,
        iterations,
        median_us: elapsed[iterations / 2] as f64 / 1000.0,
        p95_us: elapsed[(iterations * 95 / 100).min(iterations - 1)] as f64 / 1000.0,
        max_us: elapsed[iterations - 1] as f64 / 1000.0,
        allocations_per_iteration: allocations.count_total as f64 / iterations as f64,
        allocated_bytes_per_iteration: allocations.bytes_total as f64 / iterations as f64,
    }
}

/// Run reproducible query, identity, and sampling workloads and say in lines of text what they took.
/// Latencies use the allocation-counter allocator; allocation counts cover only
/// the calling thread, not asynchronous disk workers. Fixture setup is excluded.
pub fn run(iterations: usize) -> anyhow::Result<String> {
    anyhow::ensure!(
        (1..=10_000).contains(&iterations),
        "iterations must be in 1..=10000"
    );
    let mut measurements = crate::service::benchmarks::run(iterations)?;
    measurements.extend(crate::resources::benchmarks::run(iterations)?);
    let mut report = format!(
        "{} build; 1000 catalog entries, 200 windows, 1000 processes (256 active), 64 targets\n\
         allocations are those of the calling thread, with the synthetic provider and counter updates\n",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
    );
    for it in measurements {
        writeln!(
            report,
            "{}: median {:.1} us, p95 {:.1} us, max {:.1} us; {:.1} allocations, {:.0} bytes ({} times)",
            it.name,
            it.median_us,
            it.p95_us,
            it.max_us,
            it.allocations_per_iteration,
            it.allocated_bytes_per_iteration,
            it.iterations,
        )?;
    }
    Ok(report)
}
