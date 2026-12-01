use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=miplib");
    println!("cargo:rerun-if-env-changed=RIFT_GMP_PREFIX");

    let output =
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("rift-solchecker");
    let compiler = cc::Build::new().cpp(true).opt_level(2).get_compiler();
    let mut command = compiler.to_command();
    command.arg("-std=c++17");
    let gmp_prefix = env::var_os("RIFT_GMP_PREFIX")
        .map(PathBuf::from)
        .or_else(|| {
            if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
                return None;
            }
            let brew = Command::new("brew")
                .args(["--prefix", "gmp"])
                .output()
                .ok()?;
            brew.status
                .success()
                .then(|| PathBuf::from(String::from_utf8_lossy(&brew.stdout).trim()))
        });
    if let Some(prefix) = gmp_prefix {
        command.arg("-I").arg(prefix.join("include"));
        command.arg("-L").arg(prefix.join("lib"));
    }
    let status = command
        .args([
            "miplib/gmputils.cpp",
            "miplib/model.cpp",
            "miplib/mpsinput.cpp",
            "miplib/main.cpp",
            "-lgmp",
            "-lz",
            "-o",
        ])
        .arg(&output)
        .status()
        .expect("run the C++ compiler for rift-solchecker");
    assert!(
        status.success(),
        "build rift-solchecker: install the GMP and zlib development headers or set RIFT_GMP_PREFIX"
    );
    println!("cargo:rustc-env=RIFT_BUILT_SOLCHECKER={}", output.display());
}
