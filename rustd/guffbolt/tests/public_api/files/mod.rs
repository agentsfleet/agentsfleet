//! The file tools over a real directory: `LocalEnv` rooted in a scratch
//! directory, the tools built with `Tools::builder().with_env`, and each call
//! dispatched the way a loop dispatches it. Every answer is read as the model
//! reads it, and every write is checked on disk.

use std::sync::Arc;

use guffbolt::tools::env::{
    Env, EnvError, EnvErrorKind, EnvFuture, FileContent, Found, Listing, Process, ProcessId,
    Search, Spawn,
};
use guffbolt::tools::search::{Deferred, ToolSearch};
use guffbolt::tools::{Context, ContextTool, LocalEnv, ToolsConfig, Typed};
use guffbolt::{CallRef, MediaType, ToolOutput, ToolSpec, Tools};
use serde_json::{Value, json};
use tempfile::TempDir;

mod apply_patch;
mod apply_patch_moves;
mod apply_patch_refusals;
mod attachment;
mod faulty_disk;
mod grep;
mod grep_binary;
mod image;
mod listing;
mod named_pipe;
mod path_gate;
mod read;
mod read_only_disk;
mod tool_search;
mod write;

/// What one read of the environment carries: 8 MiB.
const ONE_READ: usize = 8 * 1024 * 1024;
/// The most an image may weigh: 5 MiB.
const IMAGE_MAX: usize = 5 * 1024 * 1024;
/// What `ls` and `find` say when they stop at their limit.
const LIMIT_REACHED: &str = "... limit reached; narrow the path or the pattern";
/// What a refused path reads back after it.
const LEAVES: &str = "leaves the working directory";

/// A scratch working directory and the environment rooted in it.
struct Desk {
    directory: TempDir,
    env: LocalEnv,
}

impl Desk {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("a scratch directory");
        let env = LocalEnv::new(directory.path()).expect("the directory exists");
        Self { directory, env }
    }

    fn path(&self, relative: &str) -> std::path::PathBuf {
        self.directory.path().join(relative)
    }

    /// Writes `bytes` at `relative`, making its directories.
    fn put(&self, relative: &str, bytes: impl AsRef<[u8]>) {
        let path = self.path(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("directories made");
        }
        std::fs::write(path, bytes).expect("written");
    }

    /// The text at `relative`, or `None` when nothing is there.
    fn text(&self, relative: &str) -> Option<String> {
        std::fs::read_to_string(self.path(relative)).ok()
    }

    /// Every file tool, `image` showing pictures when `image_input` says so.
    fn tools(&self, image_input: bool) -> Tools<ContextTool<'_>> {
        let config = ToolsConfig::new(["file_*", "apply_patch", "image", "ls", "find", "grep"])
            .expect("names and patterns");
        Tools::builder()
            .with_env(&self.env)
            .with_image_input(image_input)
            .build(&config)
            .expect("the environment is given")
    }
}

/// Calls `name` with `arguments` the way a loop dispatches a call.
async fn call(tools: &Tools<ContextTool<'_>>, name: &str, arguments: Value) -> ToolOutput {
    let call_ref = CallRef {
        step: 1,
        index: 0,
        call_id: "call-1".to_owned(),
    };
    let context = Context {
        call_ref: &call_ref,
        run_id: "run-1",
        wake: None,
    };
    tools.dispatch(name, &arguments, context).await
}

/// The code a failed call carries, by its spelling.
fn code(output: &ToolOutput) -> Option<&'static str> {
    output.error_code.map(guffbolt::ErrorCode::as_str)
}

/// A small tree: files at two depths, a dotfile, `.git`, and a link.
fn tree(desk: &Desk) {
    desk.put("README.md", "read me\n");
    desk.put(".env", "KEY=1\n");
    desk.put("src/a.rs", "fn alpha() {}\n// TODO: tidy\n");
    desk.put("src/b.rs", "fn beta() {}\n");
    desk.put("src/deep/c.rs", "fn gamma() { todo!() }\n");
    desk.put("docs/guide.txt", "Caf\u{00e9} guide\nTODO later\n");
    desk.put(".git/HEAD", "TODO: never read\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink(desk.path("src/a.rs"), desk.path("link.rs")).expect("linked");
}

/// The patch around a body of hunks.
fn wrapped(body: &str) -> String {
    format!("*** Begin Patch\n{body}\n*** End Patch")
}

/// A `width` by `height` picture no compressor shrinks: each pixel's four
/// channels from a xorshift, so its PNG weighs about its raw size.
pub(super) fn fill_noise_rgba(width: u32, height: u32) -> ::image::RgbaImage {
    let pixel_count = usize::try_from(width)
        .expect("width fits usize")
        .checked_mul(usize::try_from(height).expect("height fits usize"))
        .expect("pixel count fits usize");
    let mut raw = vec![0u8; pixel_count.checked_mul(4).expect("byte count fits usize")];
    let mut state = 0x9e37_79b9_u32;
    for px in raw.as_chunks_mut::<4>().0 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *px = state.to_le_bytes();
    }
    ::image::RgbaImage::from_raw(width, height, raw).expect("noise RGBA buffer matches dimensions")
}
