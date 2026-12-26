//! Each section's values reach the runtime the plane is built from, and each
//! unsafe value refuses startup.

mod memory;
mod reach_core;
mod reach_services;
mod refusals;

use std::io::Write as _;

use af_core::env::MapEnv;

use super::ConfigBuilder;
use super::tuning::Tuning;

type Checked = Result<(), Box<dyn std::error::Error>>;

fn written(text: &str) -> Result<tempfile::NamedTempFile, Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(text.as_bytes())?;
    Ok(file)
}

fn configured<'a>(
    file: &'a tempfile::NamedTempFile,
    environment: &'a MapEnv,
) -> Result<super::Config<'a, MapEnv>, Box<dyn std::error::Error>> {
    Ok(ConfigBuilder::new(environment)
        .file(Some(file.path()))
        .build()?)
}

fn tuned(text: &str) -> Result<Tuning, Box<dyn std::error::Error>> {
    let (file, environment) = (written(text)?, MapEnv::default());
    Ok(configured(&file, &environment)?
        .runtime
        .operations
        .tuning
        .clone())
}
