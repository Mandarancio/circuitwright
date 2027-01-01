//! Compiles the grammar of `.ecl`, which `tree-sitter generate` has written.

fn main() {
    let folder = std::path::Path::new("../../grammars/tree-sitter-ecl/src");
    println!("cargo:rerun-if-changed={}", folder.join("parser.c").display());
    cc::Build::new().std("c11").include(folder).file(folder.join("parser.c")).warnings(false).compile("tree-sitter-ecl");
}
