use std::{
    env, fs, io,
    path::{Path, PathBuf},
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
