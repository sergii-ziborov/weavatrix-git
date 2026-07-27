use std::{
    error::Error,
    hint::black_box,
    time::{Duration, Instant},
};

pub struct Stats {
    values: Vec<Duration>,
}

impl Stats {
    fn new(mut values: Vec<Duration>) -> Self {
        values.sort_unstable();
        Self { values }
    }

    pub fn p50_ms(&self) -> f64 {
        self.percentile(50).as_secs_f64() * 1_000.0
    }

    pub fn p95_ms(&self) -> f64 {
        self.percentile(95).as_secs_f64() * 1_000.0
    }

    fn percentile(&self, percentile: usize) -> Duration {
        self.values[(self.values.len() * percentile / 100).min(self.values.len() - 1)]
    }
}

pub fn measure_three<T>(
    iterations: usize,
    mut first: impl FnMut() -> Result<T, Box<dyn Error + Send + Sync>>,
    mut second: impl FnMut() -> Result<T, Box<dyn Error + Send + Sync>>,
    mut third: impl FnMut() -> Result<T, Box<dyn Error + Send + Sync>>,
) -> Result<[Stats; 3], Box<dyn Error + Send + Sync>> {
    for _ in 0..3 {
        black_box(first()?);
        black_box(second()?);
        black_box(third()?);
    }
    let mut values = std::array::from_fn(|_| Vec::with_capacity(iterations));
    for iteration in 0..iterations {
        match iteration % 3 {
            0 => {
                sample(&mut values[0], &mut first)?;
                sample(&mut values[1], &mut second)?;
                sample(&mut values[2], &mut third)?;
            }
            1 => {
                sample(&mut values[1], &mut second)?;
                sample(&mut values[2], &mut third)?;
                sample(&mut values[0], &mut first)?;
            }
            _ => {
                sample(&mut values[2], &mut third)?;
                sample(&mut values[0], &mut first)?;
                sample(&mut values[1], &mut second)?;
            }
        }
    }
    Ok(values.map(Stats::new))
}

fn sample<T>(
    values: &mut Vec<Duration>,
    operation: &mut impl FnMut() -> Result<T, Box<dyn Error + Send + Sync>>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let start = Instant::now();
    black_box(operation()?);
    values.push(start.elapsed());
    Ok(())
}
