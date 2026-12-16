//! The game's side of a bevy_playtest run (`docs/bevy-playtest.md`, `tests/playtest.rs`), only
//! built with the `playtest` feature.
//!
//! The harness launches the binary with no arguments in a throwaway folder whose top level
//! links back to the project (on Windows without developer mode it can't make the links, and
//! the folder starts empty). A link would let the bot's actions through to the real tree: the
//! map editor saves `assets/maps/civilization.map.ron`, the save button writes
//! `savegame.json`. So the run gets its own copies of those (the whole of `assets/` is a few MB).

use std::path::Path;

/// Files at the project root the game reads or writes from its working folder.
const ROOT_FILES: &[&str] = &["savegame.json"];

/// Under a playtest scenario, outside the project folder: replaces the harness's links with
/// copies. Outside a scenario, does nothing.
pub fn prepare() {
    if std::env::var_os("BEVY_PLAYTEST_SCENARIO").is_none() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if std::env::current_dir().is_ok_and(|dir| dir != root)
        && let Err(e) = workdir(root)
    {
        eprintln!("playtest: could not set up the working folder: {e}");
    }
}

fn workdir(root: &Path) -> std::io::Result<()> {
    let assets = Path::new("assets");
    unlink(assets)?;
    copy(&root.join("assets"), assets)?;
    for name in ROOT_FILES {
        let to = Path::new(name);
        unlink(to)?;
        if root.join(name).is_file() {
            std::fs::copy(root.join(name), to)?;
        }
    }
    // Session logs (`chronicle_core::create_session_log`) stay in the run's folder too.
    unlink(Path::new("logs"))
}

/// Removes a link (or a junction) the harness left, never a real file or folder.
fn unlink(path: &Path) -> std::io::Result<()> {
    let Ok(meta) = path.symlink_metadata() else {
        return Ok(());
    };
    if meta.is_symlink() || is_junction(path) {
        // A directory link is removed as a directory on Windows, as a file on Unix.
        std::fs::remove_dir(path).or_else(|_| std::fs::remove_file(path))
    } else {
        Err(std::io::Error::other(format!(
            "{} is a real file in the working folder",
            path.display()
        )))
    }
}

#[cfg(windows)]
fn is_junction(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    path.symlink_metadata()
        .is_ok_and(|m| m.file_attributes() & REPARSE_POINT != 0)
}

#[cfg(not(windows))]
fn is_junction(_: &Path) -> bool {
    false
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}
