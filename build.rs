fn main() {
    println!("cargo:rerun-if-env-changed=NIX_LD_LIBRARY_PATH");
    #[cfg(target_os = "linux")]
    if let Ok(nix_ld) = std::env::var("NIX_LD_LIBRARY_PATH") {
        let mut dirs: Vec<&str> = nix_ld.split(':').filter(|s| !s.is_empty()).collect();
        if std::path::Path::new("/run/opengl-driver/lib").exists() {
            dirs.push("/run/opengl-driver/lib");
        }
        if !dirs.is_empty() {
            println!("cargo:rustc-link-arg=-Wl,-rpath,{}", dirs.join(":"));
        }
    }
}
