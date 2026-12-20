// Rebuild when the release pipeline stamps a different version or commit
// (see src/version.rs).
fn main() {
    println!("cargo:rerun-if-env-changed=OPENDTF_BUILD_VERSION");
    println!("cargo:rerun-if-env-changed=OPENDTF_BUILD_COMMIT");
}
