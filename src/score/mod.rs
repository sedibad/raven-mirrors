//! Scoring model that ranks tested mirrors by a weighted combination of signals.
#![allow(unused_imports)]

mod explain;
mod input;
mod model;
mod normalize;

pub use input::{Component, Metrics, Scales, ScoreError, Weights};
pub use model::{Model, Part, Ranked, Ranking, Rejected, Score};
pub use normalize::coefficient_of_variation;
