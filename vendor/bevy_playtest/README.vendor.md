# bevy_playtest (vendored)

bevy_playtest 0.39.0 from crates.io, unchanged except for one line in
`src/battery.rs` (`populate_symlink_tree`): `entry.file_type().map(..)` became
`entry.file_type().ok().map(..)`, since the Windows branch matches it as an `Option`
and the published crate does not compile on Windows. Remove this copy and the
`[patch.crates-io]` entry once upstream ships the fix.
