//! Per-user Open With candidates. Only Windows changes the user's default app.
use std::{env, io};

const FILE_TYPES: &str = include_str!("../../packaging/file_types.txt");
const REGISTRY: &str = include_str!("../../packaging/associations.txt");
const REGISTERED: &str = r"Software\RegisteredApplications";
const INSTALLER: &str = r"Software\Maker\Installer";

#[derive(Clone, Copy)]
struct Edition {
    id: &'static str,
    name: &'static str,
}

const INSTALLED: Edition = Edition {
    id: "Maker",
    name: "Maker",
};
const PORTABLE: Edition = Edition {
    id: "MakerPortable",
    name: "Maker Portable",
};

fn current() -> io::Result<(Edition, String)> {
    let exe = env::current_exe()?
        .into_os_string()
        .into_string()
        .map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "Invalid Maker executable path")
        })?;
    // The MSI marker survives unregistering via Settings.
    let installed =
        registry::get(INSTALLER, "Executable")?.is_some_and(|path| path.eq_ignore_ascii_case(&exe));
    Ok((if installed { INSTALLED } else { PORTABLE }, exe))
}

pub(super) fn registered_name() -> &'static str {
    current().map_or("Maker", |(edition, _)| edition.name)
}

pub(super) fn is_registered() -> bool {
    current().is_ok_and(|(edition, exe)| edition.owns_registration(&exe).unwrap_or(false))
}

pub(super) fn register() -> io::Result<()> {
    let (edition, exe) = current()?;
    // Publish RegisteredApplications last. If a write fails, restore the
    // previous portable path and avoid leaving partially updated commands.
    let mut changed = Vec::new();
    let result = edition.visit(&exe, |key, name, value| {
        let previous = registry::get(key, name)?;
        if previous.as_deref() != Some(value) {
            registry::set(key, name, value)?;
            changed.push((key.to_owned(), name.to_owned(), previous));
        }
        Ok(())
    });
    if result.is_err() {
        for (key, name, previous) in changed.iter().rev() {
            let _ = match previous {
                Some(value) => registry::set(key, name, value),
                None => registry::delete_value(key, name),
            };
        }
    }
    registry::notify();
    result
}

pub(super) fn unregister() -> io::Result<()> {
    let (edition, exe) = current()?;
    // A different portable executable may have taken over since Settings opened.
    if !edition.owns_registration(&exe)? {
        return Ok(());
    }
    for (ext, _) in extensions() {
        let prog_id = format!("{}.{ext}", edition.id);
        // Other apps share the extension key. Delete only our named value.
        registry::delete_value(
            &format!(r"Software\Classes\.{ext}\OpenWithProgids"),
            &prog_id,
        )?;
        registry::delete_tree(&format!(r"Software\Classes\{prog_id}"))?;
    }
    registry::delete_value(REGISTERED, edition.name)?;
    registry::delete_tree(&edition.capabilities())?;
    registry::notify();
    Ok(())
}

fn extensions() -> impl Iterator<Item = (&'static str, &'static str)> {
    FILE_TYPES.lines().flat_map(|line| {
        let mut values = line.split_whitespace();
        let icon = values.next().expect("missing icon ID");
        values.map(move |ext| (ext, icon))
    })
}

impl Edition {
    fn capabilities(self) -> String {
        format!(r"Software\{}\Capabilities", self.id)
    }

    fn owns_registration(self, exe: &str) -> io::Result<bool> {
        let caps = self.capabilities();
        Ok(
            registry::get(REGISTERED, self.name)?.as_ref() == Some(&caps)
                && registry::get(&caps, "ApplicationIcon")?
                    .is_some_and(|icon| icon.eq_ignore_ascii_case(&format!(r#""{exe}",0"#))),
        )
    }

    /// The installer consumes the same key|name|value templates. Complete all
    /// placeholder substitutions before inserting an arbitrary executable path.
    fn visit(
        self,
        exe: &str,
        mut write: impl FnMut(&str, &str, &str) -> io::Result<()>,
    ) -> io::Result<()> {
        for line in REGISTRY.lines() {
            let template = line.replace("{id}", self.id).replace("{name}", self.name);
            let mut apply = |row: &str| {
                let (key, fields) = row.split_once('|').expect("missing registry key");
                let (name, value) = fields.split_once('|').expect("missing registry value");
                write(key, name, &value.replace("{exe}", exe))
            };
            if template.contains("{ext}") {
                for (ext, icon) in extensions() {
                    apply(
                        &template
                            .replace("{ext}", ext)
                            .replace("{type}", &ext.to_ascii_uppercase())
                            .replace("{icon}", icon),
                    )?;
                }
            } else {
                apply(&template)?;
            }
        }
        Ok(())
    }
}

mod registry {
    use std::{ffi::c_void, io, ptr};

    const HKCU: isize = 0x80000001u32 as i32 as isize;
    const REG_SZ: u32 = 1;
    const RRF_RT_REG_SZ: u32 = 2;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_PATH_NOT_FOUND: i32 = 3;
    const ERROR_MORE_DATA: i32 = 234;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegSetKeyValueW(
            root: isize,
            key: *const u16,
            name: *const u16,
            kind: u32,
            data: *const c_void,
            size: u32,
        ) -> i32;
        fn RegGetValueW(
            root: isize,
            key: *const u16,
            name: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> i32;
        fn RegDeleteKeyValueW(root: isize, key: *const u16, name: *const u16) -> i32;
        fn RegDeleteTreeW(root: isize, key: *const u16) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHChangeNotify(event: i32, flags: u32, item1: *const c_void, item2: *const c_void);
    }

    pub(super) fn notify() {
        const SHCNE_ASSOCCHANGED: i32 = 0x08000000;
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, 0, ptr::null(), ptr::null()) }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain([0]).collect()
    }

    fn check(status: i32) -> io::Result<()> {
        match status {
            0 => Ok(()),
            code => Err(io::Error::from_raw_os_error(code)),
        }
    }

    pub(super) fn get(key: &str, name: &str) -> io::Result<Option<String>> {
        let key = wide(key);
        let name = wide(name);
        let mut buffer = vec![0u16; 300];
        loop {
            let mut size = (buffer.len() * 2) as u32;
            let status = unsafe {
                RegGetValueW(
                    HKCU,
                    key.as_ptr(),
                    name.as_ptr(),
                    RRF_RT_REG_SZ,
                    ptr::null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            match status {
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(None),
                ERROR_MORE_DATA if (size as usize) > buffer.len() * 2 && size <= 131072 => {
                    buffer.resize(size as usize / 2 + 1, 0);
                }
                _ => {
                    check(status)?;
                    let len = (size as usize / 2).saturating_sub(1);
                    return String::from_utf16(&buffer[..len])
                        .map(Some)
                        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err));
                }
            }
        }
    }

    pub(super) fn set(key: &str, name: &str, value: &str) -> io::Result<()> {
        let value = wide(value);
        check(unsafe {
            RegSetKeyValueW(
                HKCU,
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        })
    }

    fn deleted(status: i32) -> io::Result<()> {
        match status {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
            code => check(code),
        }
    }

    pub(super) fn delete_tree(key: &str) -> io::Result<()> {
        deleted(unsafe { RegDeleteTreeW(HKCU, wide(key).as_ptr()) })
    }

    pub(super) fn delete_value(key: &str, name: &str) -> io::Result<()> {
        deleted(unsafe { RegDeleteKeyValueW(HKCU, wide(key).as_ptr(), wide(name).as_ptr()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const TEST_EXE: &str = r"C:\경로 with spaces\{ext}\Maker.exe";

    fn entries(edition: Edition) -> HashMap<(String, String), String> {
        let mut rows = HashMap::new();
        edition
            .visit(TEST_EXE, |key, name, data| {
                assert!(!key.contains("UserChoice"));
                if key.starts_with(r"Software\Classes\.") {
                    assert!(key.ends_with(r"\OpenWithProgids") && !name.is_empty());
                    assert!(data.is_empty());
                }
                let old = rows.insert((key.to_owned(), name.to_owned()), data.to_owned());
                assert!(old.is_none(), "duplicate entry {key} {name}");
                Ok(())
            })
            .unwrap();
        rows
    }

    #[test]
    fn installed_and_portable_can_coexist() {
        let installed = entries(INSTALLED);
        let portable = entries(PORTABLE);
        assert!(installed.keys().all(|key| !portable.contains_key(key)));
        for edition in [INSTALLED, PORTABLE] {
            let rows = entries(edition);
            let caps = &rows[&(REGISTERED.into(), edition.name.into())];
            assert_eq!(caps, &edition.capabilities());
            for (ext, icon) in extensions() {
                let id = format!("{}.{ext}", edition.id);
                assert_eq!(
                    rows[&(format!(r"{caps}\FileAssociations"), format!(".{ext}"))],
                    id
                );
                assert!(rows.contains_key(&(
                    format!(r"Software\Classes\.{ext}\OpenWithProgids"),
                    id.clone()
                )));
                assert_eq!(
                    rows[&(format!(r"Software\Classes\{id}\DefaultIcon"), String::new())],
                    format!(r#""{TEST_EXE}",-{icon}"#)
                );
                assert_eq!(
                    rows[&(
                        format!(r"Software\Classes\{id}\shell\open\command"),
                        String::new()
                    )],
                    format!(r#""{TEST_EXE}" "%1""#)
                );
            }
        }
    }

    #[test]
    fn file_types_cover_media_and_source_but_exclude_archives_and_executables() {
        let icons: HashMap<_, _> = extensions().collect();
        assert_ne!(icons["md"], icons["js"]);
        assert_ne!(icons["md"], icons["txt"]);
        for ext in ["pdf", "png", "mp3", "mp4", "json", "rs", "svg"] {
            assert!(icons.contains_key(ext), "{ext}");
        }
        for ext in [
            "zip", "7z", "rar", "tar", "gz", "xz", "exe", "msi", "dll", "com", "bat", "cmd",
        ] {
            assert!(!icons.contains_key(ext), "{ext}");
        }
    }
}
