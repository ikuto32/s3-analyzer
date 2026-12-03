// DirectML is only used with `--device dml`. Delay-loading it lets s3.exe start (and report what is
// wrong) even when DirectML.dll next to it cannot be loaded, instead of Windows refusing to start
// the process without any message (exit code 0xC0000135).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("TARGET").map_or(false, |t| t.ends_with("windows-msvc")) {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:DirectML.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
