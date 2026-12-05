use serde_json::Value;
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const MAX_THEME_BYTES: u64 = 32 * 1024;
const UI_COLORS: [&str; 13] = [
    "background",
    "panel",
    "chrome",
    "menu",
    "control",
    "selected",
    "border",
    "accent",
    "thumb",
    "thumb_hover",
    "foreground",
    "muted",
    "line_number",
];
const DIFF_COLORS: [&str; 4] = [
    "added_text",
    "added_background",
    "removed_text",
    "removed_background",
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    Graphite,
    Midnight,
    Paper,
    VscDark,
    VscLight,
}

impl Theme {
    pub const ALL: [Self; 7] = [
        Self::Dark,
        Self::Light,
        Self::Graphite,
        Self::Midnight,
        Self::Paper,
        Self::VscDark,
        Self::VscLight,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Graphite => "graphite",
            Self::Midnight => "midnight",
            Self::Paper => "paper",
            Self::VscDark => "vsc-dark",
            Self::VscLight => "vsc-light",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Dark => "theme.dark",
            Self::Light => "theme.light",
            Self::Graphite => "theme.graphite",
            Self::Midnight => "theme.midnight",
            Self::Paper => "theme.paper",
            Self::VscDark => "theme.vsc_dark",
            Self::VscLight => "theme.vsc_light",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.name() == name)
    }

    pub const fn from_dark(dark: bool) -> Self {
        if dark { Self::Dark } else { Self::Light }
    }

    pub const fn dark(self) -> bool {
        matches!(
            self,
            Self::Dark | Self::Graphite | Self::Midnight | Self::VscDark
        )
    }

    fn bundled(self) -> &'static str {
        match self {
            Self::Dark => include_str!("themes/dark.json"),
            Self::Light => include_str!("themes/light.json"),
            Self::Graphite => include_str!("themes/graphite.json"),
            Self::Midnight => include_str!("themes/midnight.json"),
            Self::Paper => include_str!("themes/paper.json"),
            Self::VscDark => include_str!("themes/vsc-dark.json"),
            Self::VscLight => include_str!("themes/vsc-light.json"),
        }
    }

    pub fn palette(self, file: Option<&str>) -> Palette {
        let built_in: Value = serde_json::from_str(self.bundled()).expect("valid built-in theme");
        let overrides = directory().ok().and_then(|folder| {
            let path = if let Some(file) = file.filter(|file| is_theme_filename(file)) {
                folder.join(file)
            } else {
                folder.join(format!("{}.json", self.name()))
            };
            parse(&read(&path).ok()?).ok()
        });
        Palette {
            built_in,
            overrides,
        }
    }
}

pub fn directory() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|root| PathBuf::from(root).join("Maker").join("themes"))
        .ok_or_else(|| io::Error::other(crate::i18n::text("ui.could.not.find.the.settings.path")))
}

pub fn is_theme_filename(name: &str) -> bool {
    let path = Path::new(name);
    !name
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':'))
        && path.file_stem().is_some()
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
}

fn reserved(name: &str) -> bool {
    let stem = Path::new(name).file_stem().and_then(|stem| stem.to_str());
    Theme::ALL
        .iter()
        .any(|theme| stem.is_some_and(|stem| theme.name().eq_ignore_ascii_case(stem)))
}

#[derive(Debug)]
pub struct ThemeFile {
    pub filename: String,
    pub base: Theme,
}

impl ThemeFile {
    pub fn label(&self) -> &str {
        Path::new(&self.filename)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(&self.filename)
    }
}

pub fn files() -> Vec<ThemeFile> {
    let mut files: Vec<_> = directory()
        .ok()
        .and_then(|folder| fs::read_dir(folder).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let filename = entry.file_name().into_string().ok()?;
            if !is_theme_filename(&filename)
                || reserved(&filename)
                || !entry.file_type().ok()?.is_file()
            {
                return None;
            }
            let base = validate(&parse(&read(&entry.path()).ok()?).ok()?)?;
            Some(ThemeFile { filename, base })
        })
        .collect();
    files.sort_by_cached_key(|file| file.filename.to_lowercase());
    files
}

pub fn import(folder: &Path, source: &Path) -> io::Result<ThemeFile> {
    let filename = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| is_theme_filename(name))
        .ok_or_else(invalid_theme)?;
    let data = read(source)?;
    let base = validate(&parse(&data)?).ok_or_else(invalid_theme)?;
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(invalid_theme)?;
    fs::create_dir_all(folder)?;
    for index in 1.. {
        let filename = if index == 1 {
            filename.to_owned()
        } else {
            format!("{stem} ({index}).json")
        };
        if reserved(&filename) {
            continue;
        }
        let path = folder.join(&filename);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                let result = file
                    .write_all(data.as_bytes())
                    .and_then(|()| file.sync_all());
                drop(file);
                if result.is_err() {
                    let _ = fs::remove_file(path);
                }
                return result.map(|()| ThemeFile { filename, base });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if read(&path).is_ok_and(|existing| existing == data) {
                    return Ok(ThemeFile { filename, base });
                }
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

fn read(path: &Path) -> io::Result<String> {
    let file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_THEME_BYTES {
        return Err(invalid_theme());
    }
    let mut data = String::new();
    file.take(MAX_THEME_BYTES + 1).read_to_string(&mut data)?;
    if data.len() as u64 > MAX_THEME_BYTES {
        return Err(invalid_theme());
    }
    Ok(data)
}

fn parse(data: &str) -> io::Result<Value> {
    serde_json::from_str(data.strip_prefix('\u{feff}').unwrap_or(data)).map_err(|_| invalid_theme())
}

fn invalid_theme() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        crate::i18n::text("settings.invalid_theme"),
    )
}

fn validate(theme: &Value) -> Option<Theme> {
    let fields = theme.as_object()?;
    let base = if let Some(base) = fields.get("base") {
        Theme::from_name(base.as_str()?)?
    } else {
        Theme::from_dark(fields.get("dark").map_or(Some(true), Value::as_bool)?)
    };
    let mut found = false;
    let mut check = |value: &Value| -> Option<()> {
        if !value.is_null() {
            color(value)?;
            found = true;
        }
        Some(())
    };
    for key in UI_COLORS {
        if let Some(value) = fields.get(key) {
            check(value)?;
        }
    }
    for (section, keys) in [
        ("syntax", SYNTAX.as_slice()),
        ("diff", DIFF_COLORS.as_slice()),
        ("terminal", &["background", "foreground"]),
    ] {
        if let Some(group) = fields.get(section) {
            let group = group.as_object()?;
            for key in keys {
                if let Some(value) = group.get(*key) {
                    check(value)?;
                }
            }
        }
    }
    for (values, limit) in [
        (fields.get("icons"), 6),
        (theme["terminal"].get("ansi"), 16),
    ] {
        if let Some(values) = values {
            for value in values.as_array()?.iter().take(limit) {
                check(value)?;
            }
        }
    }
    found.then_some(base)
}

const SYNTAX: [&str; 17] = [
    "keyword",
    "comment",
    "string",
    "number",
    "markup",
    "function",
    "type",
    "property",
    "literal",
    "bracket_0",
    "bracket_1",
    "bracket_2",
    "unmatched_bracket",
    "diff_added",
    "diff_removed",
    "module",
    "namespace",
];

pub const SYNTAX_COLOR_COUNT: usize = SYNTAX.len();

pub fn syntax_index(color: crate::text::Color) -> usize {
    use crate::text::Color;
    match color {
        Color::Keyword => 0,
        Color::Comment => 1,
        Color::String => 2,
        Color::Number => 3,
        Color::Markup => 4,
        Color::Function => 5,
        Color::Type => 6,
        Color::Property => 7,
        Color::Literal => 8,
        Color::Bracket(0) => 9,
        Color::Bracket(1) => 10,
        Color::Bracket(_) => 11,
        Color::UnmatchedBracket => 12,
        Color::DiffAdded => 13,
        Color::DiffRemoved => 14,
        Color::Module => 15,
        Color::Namespace => 16,
    }
}

pub struct Palette {
    built_in: serde_json::Value,
    overrides: Option<serde_json::Value>,
}

fn color(value: &serde_json::Value) -> Option<u32> {
    let [r, g, b] = value.as_array()?.as_slice() else {
        return None;
    };
    let r = u8::try_from(r.as_u64()?).ok()?;
    let g = u8::try_from(g.as_u64()?).ok()?;
    let b = u8::try_from(b.as_u64()?).ok()?;
    Some(u32::from_le_bytes([r, g, b, 0]))
}

impl Palette {
    pub fn get(&self, key: &str) -> u32 {
        self.ui_color(key).expect("built-in color")
    }

    fn ui_color(&self, key: &str) -> Option<u32> {
        self.overrides
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(color)
            .or_else(|| self.built_in.get(key).and_then(color))
    }

    pub fn line_number(&self) -> u32 {
        self.ui_color("line_number")
            .unwrap_or_else(|| self.get("muted"))
    }

    pub fn terminal_color(&self, key: &str) -> u32 {
        self.override_color("terminal", key)
            .or_else(|| self.built_in["terminal"].get(key).and_then(color))
            .unwrap_or_else(|| self.get(key))
    }

    pub fn terminal_ansi(&self) -> [Option<u32>; 16] {
        std::array::from_fn(|index| {
            self.overrides
                .as_ref()
                .and_then(|theme| theme["terminal"]["ansi"].get(index))
                .and_then(color)
                .or_else(|| self.built_in["terminal"]["ansi"].get(index).and_then(color))
        })
    }

    pub fn syntax(&self) -> [u32; SYNTAX_COLOR_COUNT] {
        SYNTAX.map(|key| {
            let diff_key = match key {
                "diff_added" => Some("added_text"),
                "diff_removed" => Some("removed_text"),
                _ => None,
            };
            if let Some(diff_key) = diff_key {
                return self
                    .override_color("diff", diff_key)
                    .or_else(|| self.override_color("syntax", key))
                    .unwrap_or_else(|| self.built_in_diff(diff_key));
            }
            self.override_color("syntax", key)
                .or_else(|| self.built_in["syntax"].get(key).and_then(color))
                .unwrap_or_else(|| {
                    assert!(
                        matches!(key, "module" | "namespace"),
                        "built-in syntax color"
                    );
                    self.get("foreground")
                })
        })
    }

    pub fn diff_backgrounds(&self) -> [u32; 2] {
        ["added_background", "removed_background"].map(|key| {
            self.override_color("diff", key)
                .unwrap_or_else(|| self.built_in_diff(key))
        })
    }

    fn override_color(&self, section: &str, key: &str) -> Option<u32> {
        color(self.overrides.as_ref()?.get(section)?.get(key)?)
    }

    fn built_in_diff(&self, key: &str) -> u32 {
        color(&self.built_in["diff"][key]).expect("built-in diff color")
    }

    pub fn icons(&self) -> [u32; 6] {
        std::array::from_fn(|i| {
            self.overrides
                .as_ref()
                .and_then(|value| value.get("icons"))
                .and_then(|icons| icons.get(i))
                .and_then(color)
                .or_else(|| self.built_in["icons"].get(i).and_then(color))
                .expect("built-in icon color")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn importing_preserves_existing_themes_and_validates_before_copying() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("maker-theme-import-{}", std::process::id()));
        let folder = root.join("themes");
        fs::create_dir_all(&folder)?;
        let source = root.join("dark.json");
        let builtin = folder.join("dark.json");
        fs::write(&builtin, r#"{"accent":[10,20,30]}"#)?;
        let data = r#"{"base":"paper","foreground":[1,2,3],"terminal":{"ansi":[null,[20,30,40]]}}"#;
        fs::write(&source, data)?;
        let imported = import(&folder, &source)?;
        assert_eq!(imported.filename, "dark (2).json");
        assert_eq!(imported.base, Theme::Paper);
        assert_eq!(import(&folder, &source)?.filename, imported.filename);
        assert_eq!(read(&builtin)?, r#"{"accent":[10,20,30]}"#);
        let installed = folder.join(&imported.filename);
        let palette = Palette {
            built_in: parse(imported.base.bundled())?,
            overrides: Some(parse(&read(&installed)?)?),
        };
        assert_eq!(palette.get("foreground"), 0x030201);
        assert_eq!(palette.terminal_ansi()[1], Some(0x281e14));
        fs::write(&source, r#"{"foreground":[1,2,256]}"#)?;
        assert_eq!(
            import(&folder, &source).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!folder.join("dark (3).json").exists());
        let replacement = r#"{"dark":false,"accent":[60,70,80]}"#;
        fs::write(&source, replacement)?;
        let second = import(&folder, &source)?;
        assert_eq!(second.filename, "dark (3).json");
        assert_eq!(second.base, Theme::Light);
        assert_eq!(read(&installed)?, data);
        for path in [builtin, installed, folder.join(second.filename), source] {
            fs::remove_file(path)?;
        }
        fs::remove_dir(folder)?;
        fs::remove_dir(root)
    }

    #[test]
    fn vsc_dark_separates_editor_and_terminal_and_inherits_unspecified_colors() {
        let mut palette = Palette {
            built_in: serde_json::from_str(Theme::VscDark.bundled()).unwrap(),
            overrides: Some(serde_json::json!({
                "terminal": { "ansi": [[10, 20, 30]] }
            })),
        };
        assert_eq!(palette.get("background"), 0x141312);
        assert_eq!(palette.terminal_color("background"), 0x1b1a19);
        assert_eq!(palette.terminal_ansi()[0], Some(0x1e140a));
        assert_eq!(palette.terminal_ansi()[10], Some(0x8bd123));
        palette.built_in = serde_json::from_str(Theme::VscLight.bundled()).unwrap();
        palette.overrides = None;
        assert_eq!(
            palette.terminal_color("background"),
            palette.get("background")
        );
        assert_eq!(palette.line_number(), palette.get("muted"));
        assert_eq!(
            palette.syntax()[syntax_index(crate::text::Color::Module)],
            palette.get("foreground")
        );
    }

    #[test]
    fn bundled_palettes_cover_the_interface() {
        for theme in Theme::ALL {
            let palette = Palette {
                built_in: serde_json::from_str(theme.bundled()).unwrap(),
                overrides: None,
            };
            for name in [
                "background",
                "panel",
                "chrome",
                "menu",
                "control",
                "selected",
                "border",
                "accent",
                "thumb",
                "thumb_hover",
                "foreground",
                "muted",
            ] {
                assert!(
                    color(&palette.built_in[name]).is_some(),
                    "{} {name}",
                    theme.name()
                );
            }
            assert_eq!(Theme::from_name(theme.name()), Some(theme));
            assert_ne!(palette.get("foreground"), palette.get("background"));
            assert_eq!(palette.icons().len(), 6);
            assert_eq!(palette.syntax().len(), SYNTAX_COLOR_COUNT);
            for background in palette.diff_backgrounds() {
                assert_ne!(background, palette.get("background"));
            }
        }
    }
}
