//! Names the build: `specpnt --version` prints the commit and its date, so
//! two alpha builds of one version can be told apart (datapnt-convention
//! RELEASES.md). Uses only git; without it the build says `unknown`.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn main() {
    let build = match (
        git(&["rev-parse", "--short=7", "HEAD"]),
        git(&["log", "-1", "--format=%cd", "--date=short"]),
    ) {
        (Some(sha), Some(date)) => format!("{sha} {date}"),
        _ => "unknown".to_string(),
    };
    println!("cargo:rustc-env=SPECPNT_BUILD={build}");
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs/heads");
}
