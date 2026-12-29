//! raven-mirrors: rank mirrors by speed, then prove they are genuine and fresh.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod app;
mod boot;
mod cli;
mod config;
mod console;
mod country;
mod error;
mod extras;
mod fetch;
mod filter;
mod history;
mod mirror;
mod net;
mod output;
mod profile;
mod report;
mod score;
#[cfg(test)]
mod smoke;
mod speed;
mod targets;
mod tools;
mod trust;
mod ui;
mod verify;

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    match app::run(boot::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
