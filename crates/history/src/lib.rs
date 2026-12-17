//! The history of 30 days, in one SQLite file.
//!
//! Only the running app writes it. Everybody else opens it for one question and closes it at once,
//! because Windows cannot delete a file that is open, and the user can ask for that at any time.

mod block;
mod error;
mod links;
mod names;
mod platform;
mod reader;
mod records;
mod rows;
mod schema;
mod store;
mod view;

pub use error::StoreError;
pub use reader::SqliteReader;
pub use store::{FileState, PcFacts, SqliteStore, Status};
pub use view::Gap;
