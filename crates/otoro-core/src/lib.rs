//! Otoro core: TypeScript fact extraction, contract matching, ontology reconciliation
//! and impact analysis over a local SQLite workspace.

pub mod analyzer;
pub mod db;
pub mod demo;
mod demo_files;
pub mod exporter;
pub mod filter;
pub mod git;
pub mod impact;
pub mod matcher;
pub mod model;
pub mod proposals;
pub mod reconcile;
pub mod records;
pub mod search;
pub mod util;
pub mod views;
pub mod workspace;
