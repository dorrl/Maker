use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[path = "src/app/icons/file_marks.rs"]
mod file_marks;

// Pass the same glyphs and drawing primitives used by the file list to GDI+.
fn write_file_marks(output: &Path) -> io::Result<()> {
    use file_marks::*;
    use std::io::Write;
    let mut file = io::BufWriter::new(fs::File::create(output.join("file_marks.txt"))?);
    for (ext, code) in [
        ("js", 4),
        ("ts", 5),
        ("py", 6),
        ("json", 7),
        ("html", 8),
        ("sh", 11),
    ] {
        writeln!(file, "{ext} label {}", glyph(code).0)?;
    }
    let mut pixels = String::new();
    let mut pixel = |x, y, w, h, command: &str| {
        pixels.push_str(&format!("{command} {x} {y} {w} {h}\n"));
    };
    rust(&mut pixel, "rust rect", "rust clear");
    image(pixel, "image rect", "image clear");
    file.write_all(pixels.as_bytes())?;
    for (name, lines) in [
        ("video", VIDEO),
        ("component", COMPONENT),
        ("audio", &[NOTE][..]),
    ] {
        for line in lines {
            write!(file, "{name} path")?;
            for (x, y) in *line {
                write!(file, " {x} {y}")?;
            }
            writeln!(file)?;
        }
    }
    let (x, y, w, h) = NOTE_HEAD;
    writeln!(file, "audio ellipse {x} {y} {w} {h}")?;
    file.flush()
}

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
    println!("cargo:rerun-if-changed=packaging/FileIcons.cs");
    println!("cargo:rerun-if-changed=packaging/file_types.txt");
    println!("cargo:rerun-if-changed=src/app/icons/file_marks.rs");
    write_file_marks(output)?;
    let csc = PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("Microsoft.NET/Framework64/v4.0.30319/csc.exe");
    let generator = output.join("FileIcons.exe");
    let status = Command::new(csc)
        .args(["/nologo", "/optimize+", "/reference:System.Drawing.dll"])
        .arg(format!("/out:{}", generator.display()))
        .arg(r"packaging\FileIcons.cs")
        .status()?;
    if !status.success() {
        return Err(io::Error::other(
            "Could not compile the file icon generator",
        ));
    }
    let status = Command::new(generator).arg(output).status()?;
    if !status.success() {
        return Err(io::Error::other("Could not generate file type icons"));
    }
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
        .args(["/nologo", "/I"])
        .arg(output)
        .arg("/fo")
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
