//! Walk the workspace and vendor tree, require an OSI-approved license on every crate.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// SPDX identifiers we accept (OSI-approved, plus the SPDX "WITH LLVM-exception" variant).
const ALLOWED: &[&str] = &[
    "MIT",
    "MIT-0",
    "Apache-2.0",
    "BSD-0-Clause",
    "0BSD",
    "BSD-1-Clause",
    "BSD-2-Clause",
    "BSD-2-Clause-Patent",
    "BSD-3-Clause",
    "BSD-3-Clause-Clear",
    "ISC",
    "Zlib",
    "NCSA",
    "OpenSSL",
    "OFL-1.1",
    "Unlicense",
    "CC0-1.0",
    "BSL-1.0",
    "MPL-2.0",
    "MPL-1.1",
    "AGPL-3.0",
    "AGPL-3.0-only",
    "AGPL-3.0-or-later",
    "GPL-2.0",
    "GPL-2.0-only",
    "GPL-2.0-or-later",
    "GPL-3.0",
    "GPL-3.0-only",
    "GPL-3.0-or-later",
    "LGPL-2.0",
    "LGPL-2.0-only",
    "LGPL-2.0-or-later",
    "LGPL-2.1",
    "LGPL-2.1-only",
    "LGPL-2.1-or-later",
    "LGPL-3.0",
    "LGPL-3.0-only",
    "LGPL-3.0-or-later",
    "Artistic-2.0",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "BlueOak-1.0.0",
    "CDLA-Permissive-2.0",
    "ISC",
    "MIT-CMU",
    "Zlib",
    "zlib-acknowledgement",
    "Apache-2.0 WITH LLVM-exception",
];

fn main() -> ExitCode {
    let root = find_workspace_root();
    let mut crates = Vec::new();
    collect_cargo_tomls(&root.join("crates"), &mut crates);
    let vendor = root.join("vendor");
    if vendor.is_dir() {
        collect_vendor(&vendor, &mut crates);
    }
    if crates.is_empty() {
        eprintln!("license-check: no Cargo.toml files found under {}", root.display());
        return ExitCode::from(1);
    }
    let mut failed = 0;
    for path in &crates {
        match check_one(path) {
            Ok(license) => {
                println!("ok  {}  ({license})", path.display());
            }
            Err(e) => {
                eprintln!("FAIL  {}  {e}", path.display());
                failed += 1;
            }
        }
    }
    if failed > 0 {
        eprintln!("license-check: {failed} crate(s) failed the OSI allowlist");
        ExitCode::from(1)
    } else {
        println!("license-check: {} crate(s) ok", crates.len());
        ExitCode::SUCCESS
    }
}

fn find_workspace_root() -> PathBuf {
    let mut dir = std::env::current_dir().expect("cwd");
    loop {
        if dir.join("Cargo.toml").exists() && (dir.join("vendor").exists() || dir.join("crates").exists()) {
            return dir;
        }
        if !dir.pop() {
            return std::env::current_dir().unwrap();
        }
    }
}

fn collect_cargo_tomls(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_cargo_tomls(&p, out);
        } else if p.file_name().and_then(|n| n.to_str()) == Some("Cargo.toml") {
            out.push(p);
        }
    }
}

fn collect_vendor(vendor: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(vendor) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            let cargo = p.join("Cargo.toml");
            if cargo.exists() {
                out.push(cargo);
            }
        }
    }
}

fn check_one(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let license = extract_license(&text).ok_or_else(|| "no license field in Cargo.toml".to_string())?;
    if license_ok(&license) {
        Ok(license)
    } else {
        Err(format!("non-OSI or unknown license: {license}"))
    }
}

fn extract_license(toml: &str) -> Option<String> {
    // Prefer a package-table license, not a comment. Very small parser.
    let mut in_package = false;
    for raw in toml.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_package = line == "[package]" || line.starts_with("[workspace.package]");
            continue;
        }
        if !in_package || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("license") {
            let rest = rest.trim();
            if let Some(rest) = rest.strip_prefix('.') {
                // license-file is not a SPDX expression; skip, keep looking for license.
                if rest.trim_start().starts_with("file") {
                    continue;
                }
            }
            if let Some(rest) = rest.strip_prefix('=') {
                return Some(unquote(rest.trim()));
            }
        }
        if let Some(rest) = line.strip_prefix("license.workspace") {
            let rest = rest.trim();
            if rest.starts_with('=') {
                return Some("AGPL-3.0-or-later".into());
            }
        }
    }
    None
}

fn unquote(s: &str) -> String {
    let s = s.trim().trim_end_matches(',').trim();
    if (s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')) {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn license_ok(expr: &str) -> bool {
    if allowed_id(expr.trim()) {
        return true;
    }
    split_license_expr(expr).into_iter().all(|p| allowed_id(&p))
}

/// Split a SPDX expression into license ids, keeping `WITH` exceptions attached
/// (`Apache-2.0 WITH LLVM-exception` stays one id). `OR` and `AND` are separators;
/// both sides must independently be OSI-approved.
fn split_license_expr(expr: &str) -> Vec<String> {
    let normalized = expr.replace(['(', ')'], " ").replace('/', " OR ");
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < tokens.len() {
        let upper = tokens[i].to_ascii_uppercase();
        if upper == "OR" || upper == "AND" {
            if !cur.is_empty() {
                parts.push(cur);
                cur = String::new();
            }
        } else if upper == "WITH" && i + 1 < tokens.len() {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(tokens[i]);
            cur.push(' ');
            i += 1;
            cur.push_str(tokens[i]);
        } else {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(tokens[i]);
        }
        i += 1;
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

fn allowed_id(id: &str) -> bool {
    let id = id.trim().trim_matches('"');
    ALLOWED.iter().any(|a| a.eq_ignore_ascii_case(id))
}
