use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=app.ico");
    println!("cargo:rerun-if-env-changed=WIN_TWEAK_ALLOW_MISSING_MANIFEST");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));

    if target_env == "gnu" {
        let res_o = out_dir.join("app_res.o");
        let res_str = res_o
            .to_str()
            .expect("Valid UTF-8 path for resource output");

        let status = Command::new("windres.exe")
            .current_dir(&manifest_dir)
            .args(["app.rc", "-o", res_str])
            .status()
            .map_err(|e| format!("Failed to invoke windres.exe: {}. Ensure a GNU windres or llvm-windres is on PATH.", e));

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg={}", res_o.display());
            }
            Ok(s) => {
                panic!(
                    "windres.exe failed with exit code {:?} while compiling app.rc",
                    s.code()
                );
            }
            Err(e) => {
                panic!("{}", e);
            }
        }
    } else if target_env == "msvc" {
        let res_file = out_dir.join("app_res.res");
        let res_str = res_file
            .to_str()
            .expect("Valid UTF-8 path for resource output");

        let is_release = env::var("PROFILE").as_deref() == Ok("release");
        let allow_missing = env::var("WIN_TWEAK_ALLOW_MISSING_MANIFEST").as_deref() == Ok("1");
        let must_succeed = is_release && !allow_missing;

        let status = Command::new("rc.exe")
            .current_dir(&manifest_dir)
            .args(["/fo", res_str, "app.rc"])
            .status();

        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg={}", res_file.display());
            }
            Ok(s) => {
                if must_succeed {
                    panic!(
                        "rc.exe failed with exit code {:?} while compiling app.rc in release MSVC build (app.manifest/icon would be missing). Ensure Windows SDK rc.exe is on PATH, or set WIN_TWEAK_ALLOW_MISSING_MANIFEST=1 to override.",
                        s.code()
                    );
                }
                println!("cargo:warning=rc.exe returned exit code {:?}; Windows resources may not be embedded.", s.code());
            }
            Err(e) => {
                if must_succeed {
                    panic!(
                        "rc.exe not found ({}) during release MSVC build; refusing to build without embedded app.manifest/icon. Ensure Windows SDK rc.exe is on PATH, or set WIN_TWEAK_ALLOW_MISSING_MANIFEST=1 to override.",
                        e
                    );
                }
                println!("cargo:warning=rc.exe not found ({}). Windows icon/manifest will not be embedded on MSVC unless rc.exe is on PATH.", e);
            }
        }
    }
}
