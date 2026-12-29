//! Downloads, hashing, the file index and safe filesystem helpers.

mod atomic;
mod client;
mod download;
mod hash;
mod index;
mod paths;

pub use atomic::{
    read_json, read_json_async, write_atomic, write_atomic_async, write_json, write_json_async,
};
pub use client::HttpClient;
pub use download::{Downloader, Item, Progress, parse_retry_after};
pub use hash::{hex_encode, is_sha1, sha1_bytes, sha1_file, sha1_file_async};
pub use index::FileIndex;
pub use paths::{is_plain_name, safe_join};
