//! The code of a GOAT app: read from a repository archive ([archive]) and shown as one page ([document]).

pub mod archive;
pub mod document;

pub use archive::{Unpacked, pack, unpack};
pub use document::{AppPage, app_page, check_page};
