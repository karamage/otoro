//! Otoro core: TypeScript fact extraction, contract matching, ontology reconciliation
//! and impact analysis over a local SQLite workspace.

pub mod util;
pub mod model;
pub mod db;
pub mod records;
pub mod git;
pub mod filter;
pub mod analyzer;
pub mod matcher;
pub mod proposals;
pub mod reconcile;
pub mod workspace;
pub mod views;
pub mod impact;
pub mod search;
pub mod exporter;
pub mod demo;
mod demo_files;
