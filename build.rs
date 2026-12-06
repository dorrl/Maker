use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

fn main() -> io::Result<()> {
    let vendor = Path::new("vendor/pdfium/win-x64");
    println!("cargo:rerun-if-changed={}", vendor.display());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("x86_64")
    {
        return Ok(());
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        embed_icon(&output)?;
    }
    let profile = output
        .ancestors()
        .find(|path| path.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("Cargo profile output directory was not found"))?;
    fs::copy(vendor.join("pdfium.dll"), profile.join("pdfium.dll"))?;
    let notices = profile.join("pdfium-licenses");
    fs::create_dir_all(&notices)?;
    fs::copy(vendor.join("LICENSE"), notices.join("LICENSE"))?;
    fs::copy(vendor.join("VERSION"), notices.join("VERSION"))?;
    copy_notices(&vendor.join("licenses"), &notices.join("licenses"))
}

fn embed_icon(output: &Path) -> io::Result<()> {
    println!("cargo:rerun-if-changed=packaging/maker.ico");
    println!("cargo:rerun-if-changed=packaging/maker.rc");
    let host = env::var("HOST").unwrap_or_default();
    let arch = host.split('-').next().unwrap_or_default();
    let compiler = find_msvc_tools::find_windows_sdk(arch)
        .and_then(|sdk| {
            sdk.path()
                .map(|dir| dir.join("rc.exe"))
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let resource = output.join("maker-icon.res");
    let status = Command::new(compiler)
        .current_dir("packaging")
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("maker.rc")
        .status()
        .map_err(|error| {
            io::Error::other(format!(
                "Could not run the Windows SDK resource compiler: {error}"
            ))
        })?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "Could not compile the Maker icon: {status}"
        )));
    }
    println!("cargo:rustc-link-arg={}", resource.display());
    Ok(())
}

fn copy_notices(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for item in fs::read_dir(from)? {
        let item = item?;
        let destination = to.join(item.file_name());
        if item.file_type()?.is_dir() {
            copy_notices(&item.path(), &destination)?;
        } else {
            fs::copy(item.path(), destination)?;
        }
    }
    Ok(())
}
