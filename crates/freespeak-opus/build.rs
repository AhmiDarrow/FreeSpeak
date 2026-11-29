//! Build official libopus 1.5.2 from the portable C sources in
//! `third_party/opus`. Architecture-specific asm and the DNN models are
//! omitted; the float API is enough for 48 kHz mono VoIP frames.

use std::env;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest
        .join("..")
        .join("..")
        .join("third_party")
        .join("opus");
    if !root.join("include").join("opus.h").is_file() {
        panic!("vendored libopus sources missing at {}", root.display());
    }

    let mut build = cc::Build::new();
    build
        .include(&root)
        .include(root.join("include"))
        .include(root.join("celt"))
        .include(root.join("silk"))
        .include(root.join("silk/float"))
        .include(root.join("src"))
        .define("OPUS_BUILD", None)
        .define("USE_ALLOCA", None)
        .define("HAVE_ALLOCA_H", None)
        .define("HAVE_LRINT", None)
        .define("HAVE_LRINTF", None)
        .define("HAVE_STDINT_H", None)
        .define("PACKAGE_VERSION", Some("\"1.5.2\""))
        .warnings(false);
    // Always optimize the C codec; unoptimized opus is unusably slow.
    build.opt_level(2);

    let compiler = build.get_compiler();
    if compiler.is_like_msvc() {
        build.flag("/wd4244");
        build.flag("/wd4018");
        build.flag("/wd4267");
        build.flag("/wd4245");
        build.flag("/wd4146");
        build.flag("/wd4305");
        build.flag("/wd4090");
        build.define("_CRT_SECURE_NO_WARNINGS", None);
    } else {
        build.define("HAVE_ALLOCA_H", None);
        build.flag("-std=c99");
        build.flag("-fPIC");
        build.flag("-Wno-unused-function");
        build.flag("-Wno-unused-variable");
        build.flag("-Wno-unused-but-set-variable");
        build.flag("-Wno-unknown-pragmas");
        build.flag("-Wno-sign-compare");
        build.flag("-Wno-shadow");
    }

    let mut files = Vec::new();
    collect_c(&root, &mut files);
    files.sort();
    if files.is_empty() {
        panic!("no C sources under {}", root.display());
    }
    for f in &files {
        build.file(f);
        println!("cargo:rerun-if-changed={}", f.display());
    }
    println!("cargo:rerun-if-changed={}", root.display());
    let ctl = manifest.join("ctl.c");
    println!("cargo:rerun-if-changed={}", ctl.display());
    build.file(&ctl);
    build.compile("opus");
}

fn collect_c(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_c(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("c") {
            out.push(p);
        }
    }
}
