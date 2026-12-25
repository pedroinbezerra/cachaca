//! What identifies the translator in a kept translation's key is
//! `emit::key::SOURCES_DIGEST`, taken by `build.rs` over every file of the
//! crate's `src`; `key.rs` (`sources_digest_covers_every_file`) checks it.
//! No list of embedded sources is kept here any more.
