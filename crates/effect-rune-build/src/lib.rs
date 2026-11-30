//! `build.rs` helper: bundles an `@effect/ui` entry into `OUT_DIR` as one IIFE, so
//! `cargo run -p <example>` is the only command (docs/DESIGN.md section 7).
//!
//! ```no_run
//! // build.rs
//! effect_rune_build::bundle("main.ts", "COUNTER_BUNDLE");
//! // main.rs: include_bytes!(env!("COUNTER_BUNDLE"))
//! ```
//!
//! M1 bundles with `bun build` (the workspace's package manager). The `effect-rune bundle` CLI
//! (esbuild, source maps) arrives with the runner in M4, and this helper will call it so library
//! and runner bundles are built the same way.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Bundles `entry` (relative to the crate's manifest dir) into `OUT_DIR/<stem>.js`, sets the
/// compile-time env var `env_var` to that path, and asks Cargo to rebuild when the entry's
/// directory or the `@just-be/effect-rune` sources change. Panics with a fix-it message when
/// Bun or `node_modules` is missing.
pub fn bundle(entry: &str, env_var: &str) -> PathBuf {
    let manifest = PathBuf::from(var("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(var("OUT_DIR"));
    let entry = manifest.join(entry);
    let stem = entry
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("bundle");
    let out = out_dir.join(format!("{stem}.js"));

    watch(&manifest, &entry);
    if !manifest.join("node_modules").exists()
        && !workspace_root(&manifest).join("node_modules").exists()
    {
        panic!(
            "effect-rune-build: no node_modules for {}; run `bun install` at the workspace root",
            manifest.display()
        );
    }

    let bun = std::env::var("BUN").unwrap_or_else(|_| "bun".into());
    let status = Command::new(&bun)
        .current_dir(&manifest)
        .arg("build")
        .arg(&entry)
        .args([
            "--target=browser",
            "--format=iife",
            "--conditions=production",
            "--minify",
            "--outfile",
        ])
        .arg(&out)
        .status()
        .unwrap_or_else(|e| {
            panic!(
                "effect-rune-build: could not run `{bun}` ({e}); install Bun (`mise install` in \
                 the repo) or set BUN to its path"
            )
        });
    assert!(
        status.success(),
        "effect-rune-build: `bun build` failed ({status})"
    );
    println!("cargo:rustc-env={env_var}={}", out.display());
    out
}

fn var(name: &str) -> String {
    std::env::var(name)
        .unwrap_or_else(|_| panic!("effect-rune-build: {name} is not set; call it from build.rs"))
}

/// The nearest ancestor with a `Cargo.lock`, else the manifest dir.
fn workspace_root(manifest: &Path) -> PathBuf {
    manifest
        .ancestors()
        .find(|d| d.join("Cargo.lock").exists())
        .unwrap_or(manifest)
        .to_path_buf()
}

fn watch(manifest: &Path, entry: &Path) {
    println!("cargo:rerun-if-env-changed=BUN");
    println!("cargo:rerun-if-changed={}", entry.display());
    // The entry's sibling sources (not its node_modules).
    let dir = entry.parent().unwrap_or(manifest);
    if let Ok(read) = std::fs::read_dir(dir) {
        for e in read.flatten() {
            let p = e.path();
            if matches!(
                p.extension().and_then(|x| x.to_str()),
                Some("ts" | "tsx" | "js" | "json")
            ) {
                println!("cargo:rerun-if-changed={}", p.display());
            }
        }
    }
    // The adapter package, when building inside this repo.
    let package = workspace_root(manifest).join("packages/effect-rune/src");
    if package.exists() {
        println!("cargo:rerun-if-changed={}", package.display());
    }
}
