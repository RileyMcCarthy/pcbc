//! The build identity a stamp carries: sha-256 over every source file and standard-library file of the workspace's
//! crates, in path order. A change to any rule changes every stamp the binary makes, whether or not the version moves.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut all = Vec::new();
    let Ok(entries) = std::fs::read_dir(&crates) else { return };
    for e in entries.flatten() {
        for sub in ["src", "std", "build.rs", "Cargo.toml"] {
            let p = e.path().join(sub);
            println!("cargo:rerun-if-changed={}", p.display());
            if p.is_dir() {
                files(&p, &mut all);
            } else if p.is_file() {
                all.push(p);
            }
        }
    }
    all.sort();
    let mut h = Sha256::new();
    for p in &all {
        let rel = p.strip_prefix(&crates).unwrap_or(p);
        h.update(rel.to_string_lossy().replace('\\', "/").as_bytes());
        h.update([0]);
        h.update(std::fs::read(p).unwrap_or_default());
        h.update([0]);
    }
    let sha: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    println!("cargo:rustc-env=PCBC_BUILD={}", &sha[..16]);
}
