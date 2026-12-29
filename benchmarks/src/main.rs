//! TimeFault micro-benchmarks. Run with `cargo run --release -p timefault-benchmarks`.
//!
//! Numbers printed here are measured on the host that runs them; the project
//! does not claim performance advantages that were not measured.

use std::sync::Arc;
use std::time::Instant;

use chrono::{TimeZone, Utc};
use timefault_clock::{Clock, VirtualClock};
use timefault_runner::{execute_scenario, RunOptions};
use timefault_scenario::{builtin_scenarios, load_scenario};
use timefault_scheduler::TimerQueue;

fn bench<F: FnMut()>(name: &str, iterations: u32, mut f: F) {
    // Warm-up
    f();
    let start = Instant::now();
    for _ in 0..iterations {
        f();
    }
    let elapsed = start.elapsed();
    let per_op_ns = elapsed.as_nanos() as f64 / iterations as f64;
    let secs = elapsed.as_secs_f64();
    let ops = if secs > 0.0 {
        iterations as f64 / secs
    } else {
        0.0
    };
    println!("{name:<48} {per_op_ns:>12.0} ns/op   {ops:>12.0} ops/s");
}

fn main() {
    println!(
        "TimeFault benchmarks (host: {} / {})\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!(
        "{:<48} {:>15}   {:>16}",
        "benchmark", "latency", "throughput"
    );

    let start = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap();

    bench("virtual clock: advance_wall(1ms)", 200_000, || {
        let c = VirtualClock::new(start);
        c.advance_wall(chrono::Duration::milliseconds(1)).unwrap();
    });

    let shared = Arc::new(VirtualClock::new(start));
    bench("virtual clock: shared advance_wall(1us)", 200_000, || {
        shared
            .advance_wall(chrono::Duration::microseconds(1))
            .unwrap();
    });

    bench("virtual clock: wall_now() read", 1_000_000, || {
        let _ = shared.wall_now();
    });

    bench("virtual clock: monotonic_now() read", 1_000_000, || {
        let _ = Clock::monotonic_now(&*shared);
    });

    bench("virtual clock: rewind_wall(1s)", 200_000, || {
        let c = VirtualClock::new(start);
        c.rewind_wall(chrono::Duration::seconds(1)).unwrap();
    });

    // 100k timers scheduled and fired in order.
    let n_timers = 100_000usize;
    let t0 = Instant::now();
    {
        let c = VirtualClock::new(start);
        let mut q = TimerQueue::new();
        for i in 0..n_timers {
            q.schedule_at_monotonic(((n_timers - i) as u128) * 1_000_000, format!("t{i}"));
        }
        let fired = q.run_all(&c, n_timers + 10);
        assert_eq!(fired.len(), n_timers);
    }
    let timer_elapsed = t0.elapsed();
    println!(
        "{:<48} {:>15.0} ns/timer   {:>12.0} timers/s",
        "timer queue: schedule + fire 100k timers",
        timer_elapsed.as_nanos() as f64 / n_timers as f64,
        n_timers as f64 / timer_elapsed.as_secs_f64()
    );

    // Scenario loading
    let yaml = builtin_scenarios()[0].yaml;
    bench("scenario: parse + validate leap-year.yaml", 20_000, || {
        let doc = load_scenario(yaml).unwrap();
        assert!(!doc.steps.is_empty());
    });

    // Full engine execution for every built-in scenario
    let docs: Vec<_> = builtin_scenarios()
        .iter()
        .map(|b| load_scenario(b.yaml).unwrap())
        .collect();
    let opts = RunOptions {
        command: None,
        adapter: Some("engine".into()),
        reproduce_command: String::new(),
        protocol_dir: None,
    };
    let rounds = 200u32;
    let t0 = Instant::now();
    for _ in 0..rounds {
        for doc in &docs {
            let rec = execute_scenario(doc, &opts).unwrap();
            assert_eq!(rec.status, timefault_runner::RunStatus::Passed);
        }
    }
    let elapsed = t0.elapsed();
    let runs = rounds as usize * docs.len();
    println!(
        "{:<48} {:>15.0} ns/run     {:>12.0} runs/s",
        &format!("runner: all {} built-in scenarios (engine)", docs.len()),
        elapsed.as_nanos() as f64 / runs as f64,
        runs as f64 / elapsed.as_secs_f64()
    );
}
