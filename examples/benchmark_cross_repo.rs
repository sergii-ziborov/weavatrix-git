use std::{
    env,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

use weavatrix_git::{HistoryOptions, RepositoryHistory, RepositorySet};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args.len() < 3 {
        return Err("usage: benchmark_cross_repo <max-count> <iterations> <repo>...".into());
    }
    let max_count = args[0].parse()?;
    let iterations = args[1].parse()?;
    let paths = &args[2..];
    let options = HistoryOptions {
        max_commits: max_count,
        first_parent: true,
        ..HistoryOptions::default()
    };
    let set = open(paths)?;
    let expected = git_histories(paths, max_count)?;
    let actual = set.histories_parallel(options)?;
    for (history, expected) in actual.iter().zip(&expected) {
        let actual = history
            .commits
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if actual != *expected {
            return Err("cross-repository history differs from git rev-list".into());
        }
    }

    let serial = measure(iterations, || {
        set.histories(options).map(|items| item_count(&items))
    })?;
    let parallel = measure(iterations, || {
        set.histories_parallel(options)
            .map(|items| item_count(&items))
    })?;
    let reopen = measure(iterations, || {
        open(paths)?
            .histories_parallel(options)
            .map(|items| item_count(&items))
    })?;
    let git = measure(iterations, || {
        git_histories(paths, max_count).map(|items| items.iter().map(Vec::len).sum::<usize>())
    })?;
    println!("engine,mode,p50_ms,p95_ms,repositories,commits");
    print_row(
        "weavatrix-git",
        "serial",
        &serial,
        paths.len(),
        item_count(&actual),
    );
    print_row(
        "weavatrix-git",
        "parallel",
        &parallel,
        paths.len(),
        item_count(&actual),
    );
    print_row(
        "weavatrix-git",
        "reopen-parallel",
        &reopen,
        paths.len(),
        item_count(&actual),
    );
    print_row(
        "git.exe",
        "sequential-processes",
        &git,
        paths.len(),
        item_count(&actual),
    );
    Ok(())
}

fn open(paths: &[String]) -> weavatrix_git::Result<RepositorySet> {
    RepositorySet::open(
        paths
            .iter()
            .enumerate()
            .map(|(index, path)| (format!("r{index}"), path)),
    )
}

fn git_histories(
    paths: &[String],
    max: usize,
) -> Result<Vec<Vec<String>>, Box<dyn std::error::Error>> {
    paths.iter().map(|path| git_ids(path, max)).collect()
}

fn git_ids(path: impl AsRef<Path>, max: usize) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(path.as_ref())
        .args(["rev-list", "--first-parent", "--max-count"])
        .arg(max.to_string())
        .arg("HEAD")
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(String::from_utf8(output.stdout)?
        .lines()
        .map(str::to_owned)
        .collect())
}

fn item_count(items: &[RepositoryHistory]) -> usize {
    items.iter().map(|item| item.commits.len()).sum()
}

fn measure<T, E>(
    iterations: usize,
    mut operation: impl FnMut() -> Result<T, E>,
) -> Result<Vec<Duration>, E> {
    for _ in 0..3 {
        let _ = operation()?;
    }
    let mut values = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        let _ = operation()?;
        values.push(start.elapsed());
    }
    values.sort_unstable();
    Ok(values)
}

fn print_row(engine: &str, mode: &str, values: &[Duration], repositories: usize, commits: usize) {
    let p50 = values[values.len() / 2].as_secs_f64() * 1_000.0;
    let p95 = values[(values.len() * 95 / 100).min(values.len() - 1)].as_secs_f64() * 1_000.0;
    println!("{engine},{mode},{p50:.3},{p95:.3},{repositories},{commits}");
}
