//! 构建脚本：在 Windows 下使用 `windres` 将应用图标资源嵌入 `wallpaper-rs.exe`。

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set"));
    let res_obj = out_dir.join("app_icon.o");

    let status = Command::new("windres")
        .args(["assets/app.rc", "-O", "coff", "-o"])
        .arg(&res_obj)
        .status();

    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg={}", res_obj.display());
        }
        Ok(s) => {
            println!("cargo:warning=windres 退出码异常: {s}，跳过 EXE 图标嵌入");
        }
        Err(e) => {
            println!("cargo:warning=未找到 windres ({e})，跳过 EXE 图标嵌入");
        }
    }
}
