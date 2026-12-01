//! The browser's required programs in the engine's verified toolbox.

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use af_guest_wire::{BROWSER_EXECUTABLE, BROWSER_SANDBOX_HELPER};

pub(super) fn installed(root: &Path) -> bool {
    let browser = root.join(BROWSER_EXECUTABLE.trim_start_matches('/'));
    let helper = root.join(BROWSER_SANDBOX_HELPER.trim_start_matches('/'));
    fs::metadata(browser).is_ok_and(|file| file.is_file() && file.mode() & 0o111 != 0)
        && fs::metadata(helper).is_ok_and(|file| {
            file.is_file() && file.uid() == 0 && file.gid() == 0 && file.mode() & 0o7777 == 0o4755
        })
}
