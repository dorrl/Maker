use super::*;
use std::{
    cell::OnceCell, collections::HashMap, ffi::OsString, os::windows::process::CommandExt,
    process::Command, sync::atomic::AtomicU64,
};

pub(super) const FIRST: usize = 4000;
pub(super) const LABELS: [&str; 4] = ["ui.build", "ui.run", "build.check", "build.guide"];
pub(super) const LAST: usize = FIRST + MAX_EDITOR_PANES * LABELS.len() - 1;
const CHECK: usize = 2;
const GUIDE: usize = 3;

#[derive(Clone, Copy, Default)]
pub(super) struct Buttons {
    build: bool,
    run: bool,
    check: bool,
}

#[cfg(test)]
impl Buttons {
    pub(super) fn can_run(self) -> bool {
        self.run
    }
}

pub(super) struct Tools {
    directories: Vec<PathBuf>,
    programs: RefCell<HashMap<&'static str, Option<PathBuf>>>,
    node_typescript: OnceCell<bool>,
    dotnet_file_apps: OnceCell<bool>,
}

impl Tools {
    pub fn new() -> Self {
        let path = std::env::var_os("PATH").unwrap_or_default();
        Self {
            directories: std::env::split_paths(&path)
                .filter(|path| path.is_absolute())
                .collect(),
            programs: RefCell::new(HashMap::new()),
            node_typescript: OnceCell::new(),
            dotnet_file_apps: OnceCell::new(),
        }
    }

    pub(super) fn program(&self, name: &'static str) -> Option<PathBuf> {
        self.programs
            .borrow_mut()
            .entry(name)
            .or_insert_with(|| {
                self.directories
                    .iter()
                    .map(|path| path.join(name))
                    .find(|path| executable(path) && tool_ready(path, name))
            })
            .clone()
    }

    fn npm_tool(&self, name: &'static str, script: &str, folder: &Path) -> Option<Invocation> {
        let script = folder
            .ancestors()
            .chain(self.directories.iter().map(PathBuf::as_path))
            .map(|directory| directory.join("node_modules").join(script))
            .find(|path| path.is_file());
        if let Some(script) = script
            && let Some(node) = self.program("node.exe")
        {
            return Some(Invocation::new(node).arg(script));
        }
        self.program(name).map(Invocation::new)
    }

    fn node_typescript(&self) -> Option<PathBuf> {
        let node = self.program("node.exe")?;
        self.node_typescript
            .get_or_init(|| {
                Command::new(&node)
                    .args(["-p", "process.features.typescript"])
                    .creation_flags(0x08000000)
                    .output()
                    .is_ok_and(|out| {
                        out.status.success()
                            && matches!(
                                String::from_utf8_lossy(&out.stdout).trim(),
                                "strip" | "transform"
                            )
                    })
            })
            .then_some(node)
    }

    pub fn buttons(&self, path: Option<&Path>) -> Buttons {
        path.and_then(|path| self.target(path))
            .map_or_else(Buttons::default, |target| target.buttons())
    }

    fn dotnet_supports_files(&self, dotnet: &Path) -> bool {
        *self.dotnet_file_apps.get_or_init(|| {
            Command::new(dotnet)
                .arg("--list-sdks")
                .creation_flags(0x08000000)
                .output()
                .is_ok_and(|out| {
                    out.status.success()
                        && String::from_utf8_lossy(&out.stdout)
                            .lines()
                            .filter_map(|line| line.split_once('.'))
                            .any(|(major, _)| major.parse::<u32>().is_ok_and(|major| major >= 10))
                })
        })
    }

    fn target(&self, path: &Path) -> Option<Target> {
        let folder = path.parent()?;
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        let source = path.as_os_str();
        let tool = |name| self.program(name).map(Invocation::new);
        let commands = |build, run| {
            Some(Target {
                directory: folder.to_owned(),
                action: Action::Commands {
                    build,
                    run,
                    check: None,
                },
            })
        };
        let script = |name, check| {
            let program = tool(name)?;
            commands(
                Some(program.clone().arg(check).arg(source)),
                Some(program.arg(source)),
            )
        };
        let native = |program, compiler, header| {
            Some(Target {
                directory: folder.to_owned(),
                action: Action::Native {
                    program,
                    compiler,
                    header,
                },
            })
        };
        match Language::from_path(path) {
            Language::Rust => {
                if let Some(project) = project_file(folder, "Cargo.toml") {
                    let directory = project.parent()?;
                    let cargo = tool("cargo.exe")?;
                    let build = cargo.clone().arg("build");
                    let run = cargo.clone().arg("run");
                    let check = cargo.arg("check");
                    let select = |command: Invocation| {
                        if let Some((option, name)) = cargo_file_target(directory, path) {
                            command.arg(option).arg(name)
                        } else {
                            command
                        }
                    };
                    Some(Target {
                        directory: directory.to_owned(),
                        action: Action::Commands {
                            build: Some(select(build)),
                            run: Some(select(run)),
                            check: Some(select(check)),
                        },
                    })
                } else {
                    native(self.program("rustc.exe")?, Compiler::Rust, false)
                }
            }
            Language::C => {
                let (cpp, header) = c_source(path)?;
                let names = if cpp {
                    ["g++.exe", "clang++.exe"]
                } else {
                    ["gcc.exe", "clang.exe"]
                };
                if let Some(program) = names.into_iter().find_map(|name| self.program(name)) {
                    native(program, Compiler::Gnu { cpp }, header)
                } else {
                    native(self.program("cl.exe")?, Compiler::Msvc { cpp }, header)
                }
            }
            Language::Go => {
                let go = tool("go.exe")?;
                let input = if project_file(folder, "go.mod").is_some() {
                    OsStr::new(".")
                } else {
                    source
                };
                commands(
                    Some(go.clone().arg("build").arg(input)),
                    Some(go.arg("run").arg(input)),
                )
            }
            Language::Java => {
                let javac = tool("javac.exe")?;
                let java = javac.program.with_file_name("java.exe");
                let run = executable(&java).then(|| Invocation::new(java).arg(source));
                commands(Some(javac.arg(source)), run)
            }
            Language::CSharp => {
                let dotnet = tool("dotnet.exe")?;
                let (directory, build, run) = if let Some(project) = csharp_project(folder).ok()? {
                    (
                        project.parent()?.to_owned(),
                        dotnet.clone().arg("build").arg(&project),
                        dotnet.arg("run").arg("--project").arg(&project),
                    )
                } else if self.dotnet_supports_files(&dotnet.program) {
                    (
                        folder.to_owned(),
                        dotnet
                            .clone()
                            .arg("build")
                            .arg(source)
                            .arg("-p:PublishAot=false"),
                        dotnet
                            .arg("run")
                            .arg("--file")
                            .arg(source)
                            .arg("--property:PublishAot=false"),
                    )
                } else {
                    return None;
                };
                Some(Target {
                    directory,
                    action: Action::Commands {
                        check: Some(build.clone().arg("-t:Compile")),
                        build: Some(build),
                        run: Some(run),
                    },
                })
            }
            Language::Python if extension != "pyi" => {
                let python = tool("python.exe").or_else(|| tool("python3.exe"))?;
                commands(
                    Some(python.clone().arg("-m").arg("py_compile").arg(source)),
                    Some(python.arg(source)),
                )
            }
            Language::JavaScript if extension != "jsx" => script("node.exe", "--check"),
            Language::TypeScript => {
                let build = self
                    .npm_tool("tsc.exe", "typescript/lib/tsc.js", folder)
                    .map(|tsc| {
                        let tsc = tsc.arg("--noEmit");
                        if let Some(config) = project_file(folder, "tsconfig.json") {
                            tsc.arg("--project").arg(config)
                        } else {
                            tsc.arg(source)
                        }
                    });
                let run = self
                    .npm_tool("tsx.exe", "tsx/dist/cli.mjs", folder)
                    .or_else(|| self.node_typescript().map(Invocation::new))
                    .map(|runner| runner.arg(source));
                commands(build, run)
            }
            Language::Ruby => script("ruby.exe", "-c"),
            Language::Php => script("php.exe", "-l"),
            Language::Shell if extension == "zsh" => script("zsh.exe", "-n"),
            Language::Shell => script("bash.exe", "-n"),
            _ => None,
        }
    }
}

fn executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

fn tool_ready(path: &Path, name: &str) -> bool {
    let argument = match name {
        "node.exe" | "tsc.exe" | "tsx.exe" | "python.exe" | "python3.exe" => "--version",
        "dotnet.exe" => "--list-sdks",
        "bash.exe" if system_program("bash.exe").is_ok_and(|stub| same_path(&stub, path)) => {
            return false;
        }
        _ => return true,
    };
    Command::new(path)
        .arg(argument)
        .creation_flags(0x08000000)
        .output()
        .is_ok_and(|out| out.status.success() && (name != "dotnet.exe" || !out.stdout.is_empty()))
}

fn project_file(folder: &Path, name: &str) -> Option<PathBuf> {
    folder
        .ancestors()
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

fn csharp_project(folder: &Path) -> Result<Option<PathBuf>, ()> {
    for directory in folder.ancestors() {
        let preferred = directory.file_name().map(|name| {
            let mut name = name.to_owned();
            name.push(".csproj");
            directory.join(name)
        });
        if let Some(preferred) = preferred.filter(|path| path.is_file()) {
            return Ok(Some(preferred));
        }
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        let mut projects = entries.flatten().map(|entry| entry.path()).filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("csproj"))
                && path.is_file()
        });
        if let Some(project) = projects.next() {
            return if projects.next().is_none() {
                Ok(Some(project))
            } else {
                Err(())
            };
        }
    }
    Ok(None)
}

pub(super) fn c_source(path: &Path) -> Option<(bool, bool)> {
    let ext = path.extension()?.to_str()?;
    let source_ext = ext.to_ascii_lowercase();
    match source_ext.as_str() {
        "c" => Some((ext == "C", false)),
        "cpp" | "cxx" | "cc" => Some((true, false)),
        "hpp" | "hh" | "hxx" => Some((true, true)),
        "h" => Some((
            ["cc", "cpp", "cxx"]
                .iter()
                .any(|ext| path.with_extension(ext).is_file()),
            true,
        )),
        _ => None,
    }
}

fn cargo_file_target<'a>(root: &Path, path: &'a Path) -> Option<(&'static str, &'a OsStr)> {
    for (subdir, flag) in [("src/bin", "--bin"), ("examples", "--example")] {
        if let Ok(relative) = path.strip_prefix(root.join(subdir)) {
            let name = if relative.components().count() == 1 {
                relative.file_stem()?
            } else if relative.file_name()? == "main.rs" && relative.components().count() == 2 {
                relative.parent()?.file_name()?
            } else {
                return None;
            };
            return Some((flag, name));
        }
    }
    None
}

#[derive(Clone)]
struct Invocation {
    program: PathBuf,
    args: Vec<OsString>,
}

impl Invocation {
    fn new(program: PathBuf) -> Self {
        Self {
            program,
            args: Vec::new(),
        }
    }

    fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    fn script(&self) -> io::Result<String> {
        let mut command = format!("& {}", ps_literal(self.program.as_os_str())?);
        for arg in &self.args {
            command.push(' ');
            command.push_str(&ps_literal(arg)?);
        }
        Ok(format!(
            "Write-Host {}; {command}",
            ps_literal(OsStr::new(&command))?
        ))
    }
}

fn ps_literal(value: &OsStr) -> io::Result<String> {
    let value = value
        .to_str()
        .ok_or_else(|| io::Error::other(i18n::text("ui.build.invalid.path")))?;
    let mut quoted = String::from("'");
    for ch in value.chars() {
        quoted.push(ch);
        if matches!(ch, '\'' | '‘' | '’' | '‚' | '‛') {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    Ok(quoted)
}

pub(super) fn in_directory(directory: &Path, script: &str) -> io::Result<String> {
    let directory = ps_literal(directory.as_os_str())?;
    Ok(format!(
        "Push-Location -LiteralPath {directory} -ErrorAction Stop; try {{ \
         Write-Host -NoNewline ([string][char]27 + ']9;9;' + (Get-Location).ProviderPath + [char]7); \
         {script} }} finally {{ Pop-Location }}"
    ))
}

enum Compiler {
    Rust,
    Gnu { cpp: bool },
    Msvc { cpp: bool },
}

enum Action {
    Commands {
        build: Option<Invocation>,
        run: Option<Invocation>,
        check: Option<Invocation>,
    },
    Native {
        program: PathBuf,
        compiler: Compiler,
        header: bool,
    },
}

struct Target {
    directory: PathBuf,
    action: Action,
}

impl Target {
    fn buttons(&self) -> Buttons {
        match &self.action {
            Action::Commands { build, run, check } => Buttons {
                build: build.is_some(),
                run: run.is_some(),
                check: check.is_some(),
            },
            Action::Native { header, .. } => Buttons {
                build: !header,
                run: !header,
                check: true,
            },
        }
    }

    fn script(self, path: &Path, task: usize) -> io::Result<(PathBuf, String)> {
        let script = match self.action {
            Action::Commands { build, run, check } => {
                let command = match task {
                    CHECK => check,
                    1 => run,
                    _ => build,
                };
                command.ok_or_else(unavailable)?.script()?
            }
            Action::Native {
                program, compiler, ..
            } if task == CHECK => compiler.check(program, path)?.script()?,
            Action::Native {
                program,
                compiler,
                header: false,
            } => {
                let output = build_directory()?.join("program.exe");
                let compile = compiler.build(program, path, &output).script()?;
                if task == 1 {
                    format!(
                        "{compile}; if ($?) {{ {} }}",
                        Invocation::new(output).script()?
                    )
                } else {
                    compile
                }
            }
            Action::Native { .. } => return Err(unavailable()),
        };
        Ok((self.directory, script))
    }
}

fn unavailable() -> io::Error {
    io::Error::other(i18n::text("ui.build.tool.unavailable"))
}

impl Compiler {
    fn command(&self, program: PathBuf) -> Invocation {
        let command = Invocation::new(program);
        match self {
            Self::Rust => command
                .arg("--edition=2021")
                .arg("--crate-name")
                .arg("maker_program"),
            Self::Gnu { cpp } => command.arg("-x").arg(if *cpp { "c++" } else { "c" }),
            Self::Msvc { cpp: true } => command.arg("/nologo").arg("/TP").arg("/EHsc"),
            Self::Msvc { cpp: false } => command.arg("/nologo").arg("/TC"),
        }
    }

    fn check(&self, program: PathBuf, path: &Path) -> io::Result<Invocation> {
        let command = self.command(program);
        let command = match self {
            Self::Rust => command
                .arg("--crate-type=lib")
                .arg("--emit=metadata")
                .arg("-o")
                .arg(build_directory()?.join("program.rmeta")),
            Self::Gnu { .. } => command.arg("-fsyntax-only"),
            Self::Msvc { .. } => command.arg("/Zs"),
        };
        Ok(command.arg(path))
    }

    fn build(&self, program: PathBuf, path: &Path, output: &Path) -> Invocation {
        let command = self.command(program).arg(path);
        match self {
            Self::Rust | Self::Gnu { .. } => command.arg("-o").arg(output),
            Self::Msvc { .. } => {
                let mut exe = OsString::from("/Fe:");
                exe.push(output);
                let mut object = OsString::from("/Fo:");
                object.push(output.with_extension("obj"));
                command.arg(exe).arg(object)
            }
        }
    }
}

fn build_directory() -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join("Maker-build");
    fs::create_dir_all(&root)?;
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!("{}-{id}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

pub(super) fn pane_buttons(window: Handle, group: usize) -> io::Result<[Handle; LABELS.len()]> {
    let mut buttons = [0; LABELS.len()];
    for (action, (handle, label)) in buttons.iter_mut().zip(LABELS).enumerate() {
        *handle = child(
            window,
            FIRST + group * LABELS.len() + action,
            "BUTTON",
            i18n::text(label),
            BS_OWNERDRAW | WS_TABSTOP,
        )?;
        chrome::watch_control(*handle, true);
    }
    Ok(buttons)
}

impl App {
    pub(super) fn layout_build_buttons(&self, group: usize, area: Rect, visible: bool) -> i32 {
        let actions = self
            .group_document(group)
            .map_or([false; LABELS.len()], |index| {
                let doc = &self.documents[index];
                if doc.is_preview() || !doc.source_visible() {
                    [false; LABELS.len()]
                } else {
                    let buttons = doc.build_buttons;
                    [
                        buttons.build,
                        buttons.run,
                        buttons.check,
                        guide::supported(doc.language),
                    ]
                }
            });
        let count = actions.iter().filter(|&&show| show).count() as i32;
        let margin = self.px(5).min(area.width());
        let width = (area.width() - margin)
            .checked_div(count)
            .unwrap_or(0)
            .min(self.px(60));
        let mut right = area.right - margin;
        for (handle, enabled) in self.editor_panes[group]
            .build_buttons
            .into_iter()
            .zip(actions)
            .rev()
        {
            let show_button = visible && enabled && width > 0;
            if show_button {
                right -= width;
                place(handle, right, area.top + 1, width, area.height() - 2);
            }
            show(handle, show_button);
        }
        if visible && width > 0 {
            right - area.left
        } else {
            area.width()
        }
    }

    pub(super) fn run_executable(&mut self, path: &Path) -> io::Result<()> {
        let path = std::path::absolute(path)?;
        let directory = path
            .parent()
            .expect("executable path has a parent")
            .to_owned();
        let script = Invocation::new(path).script()?;
        self.open_task_terminal(directory, i18n::text(LABELS[1]), script)
    }

    pub(super) fn run_build_action(&mut self, id: usize) -> io::Result<()> {
        let (group, action) = ((id - FIRST) / LABELS.len(), (id - FIRST) % LABELS.len());
        let Some(index) = self.group_document(group) else {
            return Ok(());
        };
        let document = &self.documents[index];
        if document.is_preview() || !document.source_visible() {
            return Ok(());
        }
        if action == GUIDE {
            return self.show_language_guide(index);
        }
        let Some(path) = document.path.clone() else {
            return Ok(());
        };
        let target = self.build_tools.target(&path).ok_or_else(unavailable)?;
        if send(document.editor, EM_GETMODIFY, 0, 0) != 0 && !self.save_document(index, false)? {
            return Ok(());
        }
        let (directory, script) = target.script(&path, action)?;
        self.open_task_terminal(directory, i18n::text(LABELS[action]), script)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_header_checks_do_not_build_or_run_an_executable() -> io::Result<()> {
        let directory = PathBuf::from(r"C:\example project");
        let path = directory.join("header.hpp");
        let target = || Target {
            directory: directory.clone(),
            action: Action::Native {
                program: PathBuf::from("g++.exe"),
                compiler: Compiler::Gnu { cpp: true },
                header: true,
            },
        };
        let buttons = target().buttons();
        assert!(buttons.check && !buttons.build && !buttons.run);
        let (_, script) = target().script(&path, CHECK)?;
        assert!(script.contains("'-x' 'c++' '-fsyntax-only'"));
        assert!(script.contains(r"'C:\example project\header.hpp'"));
        assert!(!script.contains("program.exe"));
        assert!(target().script(&path, 1).is_err());

        let msvc = Compiler::Msvc { cpp: false }.check(PathBuf::from("cl.exe"), &path)?;
        assert!(msvc.args.contains(&OsString::from("/TC")));
        assert!(msvc.args.contains(&OsString::from("/Zs")));
        Ok(())
    }

    #[test]
    fn project_and_standalone_commands_select_the_right_compiler_targets() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("Maker-targets-{}", std::process::id()));
        let cargo_root = root.join("rust");
        let dotnet_root = root.join("dotnet");
        let single_root = root.join("single");
        for folder in [&cargo_root, &dotnet_root, &single_root] {
            fs::create_dir_all(folder)?;
        }
        let manifest = cargo_root.join("Cargo.toml");
        let project = dotnet_root.join("Sample.csproj");
        fs::write(&manifest, "")?;
        fs::write(&project, "")?;

        let tools = Tools::new();
        for name in ["cargo.exe", "dotnet.exe"] {
            tools
                .programs
                .borrow_mut()
                .insert(name, Some(PathBuf::from(name)));
        }
        tools.dotnet_file_apps.set(true).unwrap();
        let rust = cargo_root.join("examples").join("demo.rs");
        let (cwd, check) = tools.target(&rust).unwrap().script(&rust, CHECK)?;
        assert_eq!(cwd, cargo_root);
        assert!(check.contains("'check' '--example' 'demo'"));

        let source = dotnet_root.join("Program.cs");
        let (cwd, check) = tools.target(&source).unwrap().script(&source, CHECK)?;
        assert_eq!(cwd, dotnet_root);
        assert!(check.contains("Sample.csproj") && check.contains("-t:Compile"));
        let (_, run) = tools.target(&source).unwrap().script(&source, 1)?;
        assert!(run.contains("'run' '--project'"));

        let single = single_root.join("Standalone.cs");
        let (_, run) = tools.target(&single).unwrap().script(&single, 1)?;
        assert!(run.contains("'run' '--file'"));
        let (_, build) = tools.target(&single).unwrap().script(&single, 0)?;
        assert!(build.contains("'build'") && build.contains("Standalone.cs"));

        fs::remove_file(manifest)?;
        fs::remove_file(project)?;
        for folder in [cargo_root, dotnet_root, single_root, root] {
            fs::remove_dir(folder)?;
        }
        Ok(())
    }
}
