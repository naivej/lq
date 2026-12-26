//! Generated regression cases for the public CLI and the document library.
//! Keep slow process properties bounded. PROPTEST_CASES can raise the budget.
#[path = "properties/authors.rs"]
mod authors;
mod common;
#[path = "properties/dump.rs"]
mod dump;
#[path = "properties/edits.rs"]
mod edits;
#[path = "properties/find.rs"]
mod find;
#[path = "properties/format.rs"]
mod format;
#[path = "properties/insert.rs"]
mod insert;
#[path = "properties/layouts.rs"]
mod layouts;
#[path = "properties/math.rs"]
mod math;
#[path = "properties/notation.rs"]
mod notation;
#[cfg(windows)]
#[path = "properties/patch.rs"]
mod patch;
#[path = "properties/read.rs"]
mod read;
#[path = "properties/selectors.rs"]
mod selectors;
#[path = "properties/undo.rs"]
mod undo;
