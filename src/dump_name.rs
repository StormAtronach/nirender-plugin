//! The path of the helper's minidump (W849, W869).
//!
//! This file is the one home of the rule. The host crate (`host/src/lib.rs`) reads it with a
//! `#[path]` module: the helper writes its minidump at [`dump_path_of`] (`host/src/crash.rs`).
//! The plugin crate has it as `dump_name`: the stop box names the minidump of the helper that
//! failed (`failure.rs`), and only when that helper wrote it (`own_device::dump_of_helper`).
//! The file uses nothing of either crate.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The path of the minidump of the program `program` (its file stem) with the log `log`: the
/// name of the program, the `-restart<n>` of the log's stem, and `.dmp`, in the folder of the
/// log, or in the current folder without a log. The helper that the plugin starts after a
/// failure has `-restart<n>` at the end of its log's stem (the plugin's
/// `own_device::restart_log_name`): its minidump takes it too, so that each helper of a session
/// has its own minidump.
pub fn dump_path_of(program: &OsStr, log: Option<&str>) -> PathBuf {
    let mut name = program.to_os_string();
    if let Some(suffix) = log.and_then(restart_suffix) {
        name.push(suffix);
    }
    name.push(".dmp");

    let folder = match log.and_then(|log| Path::new(log).parent()) {
        Some(folder) => folder.to_path_buf(),
        None => PathBuf::from("."),
    };
    folder.join(name)
}

/// The `-restart<n>` at the end of the stem of the log at `log`, when it has one.
fn restart_suffix(log: &str) -> Option<&str> {
    let stem = Path::new(log).file_stem()?.to_str()?;
    let at = stem.rfind("-restart")?;
    let number = &stem[at + "-restart".len()..];
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then_some(&stem[at..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The helper of a restart (W849) has its own minidump: the suffix of its log, after the
    /// name of the program; the box of the plugin names that file.
    #[test]
    fn the_dump_of_a_restart_has_the_suffix_of_its_log() {
        let program = OsStr::new("numidium");
        assert_eq!(
            dump_path_of(program, Some("C:/game/nirender-host.log")),
            Path::new("C:/game/numidium.dmp")
        );
        assert_eq!(
            dump_path_of(program, Some("C:/game/nirender-host-restart2.log")),
            Path::new("C:/game/numidium-restart2.dmp")
        );
        assert_eq!(dump_path_of(program, None), Path::new("./numidium.dmp"));
        // No number after the word: no suffix.
        assert_eq!(
            dump_path_of(program, Some("C:/game/host-restart.log")),
            Path::new("C:/game/numidium.dmp")
        );
        assert_eq!(restart_suffix("C:/game/a-restart12"), Some("-restart12"));
    }
}
