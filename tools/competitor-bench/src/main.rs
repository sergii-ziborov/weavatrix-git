mod engines;
mod measure;
mod set_support;
mod sets;

use std::env;

use engines::{Engines, Result};
use measure::{Stats, measure_three};

fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|value| value == "--cross-repo") {
        return sets::run(&args[1..]);
    }
    let path = args.first().map_or(".", String::as_str);
    let max = parse(&args, 1, 1_000)?;
    let iterations = parse(&args, 2, 50)?;
    if iterations == 0 {
        return Err("iterations must be greater than zero".into());
    }

    let engines = Engines::open(path)?;
    let commits = engines.assert_parity(max)?;
    println!("engine,operation,p50_ms,p95_ms,items");
    history_rows(&engines, max, iterations, commits)?;
    object_rows(&engines, max, iterations, commits)?;
    index_rows(&engines, iterations)?;
    Ok(())
}

fn history_rows(engines: &Engines, max: usize, iterations: usize, commits: usize) -> Result<()> {
    rows(
        "history-warm",
        measure_three(
            iterations,
            || engines.weavatrix_history(max),
            || engines.gix_history(max),
            || engines.libgit2_history(max),
        )?,
        commits,
    );
    rows(
        "history-reopen",
        measure_three(
            iterations,
            || engines.weavatrix_reopen(max),
            || engines.gix_reopen(max),
            || engines.libgit2_reopen(max),
        )?,
        commits,
    );
    Ok(())
}

fn object_rows(engines: &Engines, max: usize, iterations: usize, commits: usize) -> Result<()> {
    let repeats = 1_000;
    rows(
        "cached-object-x1000",
        measure_three(
            iterations,
            || engines.weavatrix_object_repeat(repeats),
            || engines.gix_object_repeat(repeats),
            || engines.libgit2_object_repeat(repeats),
        )?,
        repeats,
    );
    rows(
        "history+objects",
        measure_three(
            iterations,
            || engines.weavatrix_objects(max),
            || engines.gix_objects(max),
            || engines.libgit2_objects(max),
        )?,
        commits,
    );
    Ok(())
}

fn index_rows(engines: &Engines, iterations: usize) -> Result<()> {
    let items = engines.weavatrix_index()?.len();
    rows(
        "index-read",
        measure_three(
            iterations,
            || engines.weavatrix_index(),
            || engines.gix_index(),
            || engines.libgit2_index(),
        )?,
        items,
    );
    rows(
        "index-reopen",
        measure_three(
            iterations,
            || engines.weavatrix_index_reopen(),
            || engines.gix_index_reopen(),
            || engines.libgit2_index_reopen(),
        )?,
        items,
    );
    Ok(())
}

fn parse(args: &[String], index: usize, fallback: usize) -> Result<usize> {
    Ok(args
        .get(index)
        .map(|value| value.parse())
        .transpose()?
        .unwrap_or(fallback))
}

fn row(engine: &str, operation: &str, stats: &Stats, items: usize) {
    println!(
        "{engine},{operation},{:.3},{:.3},{items}",
        stats.p50_ms(),
        stats.p95_ms()
    );
}

fn rows(operation: &str, stats: [Stats; 3], items: usize) {
    for (engine, stats) in ["weavatrix-git", "gix", "libgit2"].into_iter().zip(stats) {
        row(engine, operation, &stats, items);
    }
}
