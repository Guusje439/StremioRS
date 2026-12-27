use embed_manifest::manifest::{DpiAwareness, Setting};
use embed_manifest::{embed_manifest, new_manifest};
use std::path::{Path, PathBuf};

const BOOTSTRAP_DLL: &str = "Microsoft.WindowsAppRuntime.Bootstrap.dll";

fn profile_output_dir(out_dir: &Path) -> PathBuf {
    out_dir
        .ancestors()
        .find(|dir| dir.file_name().and_then(|name| name.to_str()) == Some("build"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            panic!(
                "unable to locate Cargo profile output directory from OUT_DIR: {}",
                out_dir.display()
            )
        })
}

fn copy_bootstrap() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").expect("target architecture is missing");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/runtime")
        .join(&arch)
        .join(BOOTSTRAP_DLL);
    if !source.is_file() {
        panic!(
            "missing Windows App Runtime bootstrap for {arch}: {}",
            source.display()
        );
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR is missing"));
    let output_dir = profile_output_dir(&out_dir);
    let destination = output_dir.join(BOOTSTRAP_DLL);
    if destination.exists() {
        std::fs::remove_file(&destination).expect("unable to replace bootstrap DLL");
    }
    std::fs::copy(&source, &destination).expect("unable to copy bootstrap DLL");
    println!("cargo:rerun-if-changed={}", source.display());
}

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let manifest = new_manifest("StremioRS")
            .dpi_awareness(DpiAwareness::PerMonitorV2)
            .long_path_aware(Setting::Enabled);
        embed_manifest(manifest).expect("unable to embed manifest file");
        copy_bootstrap();
    }
    println!("cargo:rerun-if-changed=build.rs");
}
