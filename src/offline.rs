//! Test root with no dependencies, for machines that can't reach crates.io:
//!     rustc --edition 2021 --test src/offline.rs -o /tmp/offline && /tmp/offline
//! It builds everything except main.rs, which needs the plugin SDK. Cargo does not use this file.
#![allow(dead_code)]
mod matcher;
mod send;
