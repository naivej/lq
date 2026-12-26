//! Generated regression cases for the public CLI and the document library.
//! Keep slow process properties bounded. PROPTEST_CASES can raise the budget.
mod common;
#[path = "properties/dump.rs"]
mod dump;
#[path = "properties/preview.rs"]
mod preview;
#[path = "properties/selectors.rs"]
mod selectors;
