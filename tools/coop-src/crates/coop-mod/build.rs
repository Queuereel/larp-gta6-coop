fn main() {
    println!("cargo:rerun-if-changed=src/seh.c");
    cc::Build::new()
        .file("src/seh.c")
        .warnings(false)
        .compile("coop_seh");
}
