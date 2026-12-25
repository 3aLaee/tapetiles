//! Tests of the public API, against the fixture and small synthetic inputs.

#![allow(clippy::unwrap_used, reason = "a failed helper should fail the test")]

mod files;
mod fixture;
mod parquet;
mod safety;
mod sources;
mod support;
