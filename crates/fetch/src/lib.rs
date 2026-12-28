//! Downloads, hashing, the file index and safe filesystem helpers.

mod atomic;
mod client;
mod download;
mod hash;
mod index;
mod paths;

pub use atomic::{read_json, write_atomic, write_json};
pub use client::HttpClient;
pub use download::{Downloader, Item, Progress, parse_retry_after};
pub use hash::{is_sha1, sha1_bytes, sha1_file};
pub use index::FileIndex;
pub use paths::{is_plain_name, safe_join};
