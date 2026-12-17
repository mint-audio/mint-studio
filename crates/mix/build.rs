// Origin: ~/mint/services/mix-rs/build.rs (see PORTING.md).
fn main() {
    cc::Build::new().cpp(true).std("c++14").file("vendor/shim.cpp").include("vendor").opt_level(3).warnings(false).compile("mint_stretch");
    println!("cargo:rerun-if-changed=vendor");
}
