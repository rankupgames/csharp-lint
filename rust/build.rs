use std::{env, fs, hash::{DefaultHasher, Hash, Hasher}, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=grammar");
    println!("cargo:rerun-if-changed=Cargo.lock");
    let source = include_bytes!("grammar/parser.c.zlib");
    let mut grammar_hash = DefaultHasher::new();
    include_bytes!("Cargo.lock").hash(&mut grammar_hash);
    source.hash(&mut grammar_hash);
    include_bytes!("grammar/scanner.c").hash(&mut grammar_hash);
    include_bytes!("grammar/tree_sitter/parser.h").hash(&mut grammar_hash);
    include_bytes!("grammar/tree_sitter/array.h").hash(&mut grammar_hash);
    include_bytes!("grammar/tree_sitter/alloc.h").hash(&mut grammar_hash);
    println!("cargo:rustc-env=RUG_GRAMMAR_BUILD_ID={:016x}", grammar_hash.finish());

    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(source, 64 * 1024 * 1024)
        .expect("valid compressed C# parser");
    let parser = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory")).join("parser.c");
    fs::write(&parser, bytes).expect("write C# parser");
    let mut build = cc::Build::new();
    for name in [
        "",
        "_external_scanner_create",
        "_external_scanner_destroy",
        "_external_scanner_serialize",
        "_external_scanner_deserialize",
        "_external_scanner_scan",
    ] {
        build.define(&format!("tree_sitter_c_sharp{name}"), Some(format!("tree_sitter_rug_c_sharp{name}").as_str()));
    }
    build
        .include("grammar")
        .file(parser)
        .file("grammar/scanner.c")
        .std("c11")
        .warnings(false)
        .compile("tree-sitter-rug-c-sharp");
}
