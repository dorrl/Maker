use super::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fmt::Write as _,
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, ChildStdin, Command, Stdio},
    time::{Duration, Instant},
};

pub(super) const READY: u32 = 0x805a;
pub(super) const DEFINITION: usize = 152;
pub(super) const BACK: usize = 153;

#[derive(Default)]
pub(super) struct Navigation {
    worker: Option<(PathBuf, mpsc::Sender<Query>)>,
    pending: Option<(Origin, mpsc::Receiver<io::Result<Option<Location>>>)>,
    history: Vec<Origin>,
}

struct Origin {
    path: PathBuf,
    editor: Handle,
    revision: u64,
    selection: Selection,
    scroll: Point,
}

struct Query {
    uri: String,
    position: Position,
    documents: HashMap<String, String>,
    reply: mpsc::Sender<io::Result<Option<Location>>>,
}

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
struct Position {
    line: usize,
    character: usize,
}

struct Location {
    path: PathBuf,
    position: Position,
}

impl Position {
    fn at(source: &str, offset: i32) -> Self {
        let prefix = &source[..text::byte_offset(source, offset)];
        let mut lines = prefix.split('\n');
        let mut current = lines.next().unwrap_or_default();
        let mut line = 0;
        for next in lines {
            line += 1;
            current = next;
        }
        Self {
            line,
            character: current.encode_utf16().count(),
        }
    }

    fn editor_offset(self, source: &str) -> i32 {
        let mut offset = 0;
        for (line, content) in source.split('\n').enumerate() {
            if line == self.line {
                let column = self.character.min(i32::MAX as usize) as i32;
                return offset + text::wide_offset(content, text::byte_offset(content, column));
            }
            offset += content.encode_utf16().count() as i32 + 1;
        }
        offset.saturating_sub(1)
    }
}

fn file_uri(path: &Path) -> String {
    let path = path.to_string_lossy();
    let mut uri = String::from("file://");
    let path = if let Some(network) = path.strip_prefix(r"\\?\UNC\") {
        network
    } else {
        let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
        if let Some(network) = path.strip_prefix(r"\\") {
            network
        } else {
            uri.push('/');
            path
        }
    };
    for byte in path.bytes() {
        match byte {
            b'\\' => uri.push('/'),
            b':' | b'/' | b'-' | b'.' | b'_' | b'~' => uri.push(char::from(byte)),
            byte if byte.is_ascii_alphanumeric() => uri.push(char::from(byte)),
            byte => {
                let _ = write!(uri, "%{byte:02X}");
            }
        }
    }
    uri
}

fn definition(value: &Value) -> Option<Location> {
    fn location(value: &Value) -> Option<Location> {
        let uri = value.get("targetUri").or_else(|| value.get("uri"))?;
        let range = value
            .get("targetSelectionRange")
            .or_else(|| value.get("range"))?;
        Some(Location {
            path: terminal::file_url(uri.as_str()?)?,
            position: Position::deserialize(range.get("start")?).ok()?,
        })
    }
    if let Some(items) = value.as_array() {
        items.iter().find_map(location)
    } else {
        location(value)
    }
}

impl App {
    pub(super) fn request_definition(&mut self) -> io::Result<()> {
        let Some(doc) = self
            .active
            .map(|index| &self.documents[index])
            .filter(|doc| {
                doc.language == Language::Rust && doc.source_visible() && !doc.is_preview()
            })
        else {
            self.report(i18n::text("navigation.rust_file"));
            return Ok(());
        };
        let cargo_root = |path: &Path| {
            path.parent()?
                .ancestors()
                .find(|dir| dir.join("Cargo.toml").is_file())
                .map(Path::to_owned)
        };
        let Some((path, project)) = doc
            .path
            .as_ref()
            .and_then(|path| cargo_root(path).map(|project| (path, project)))
        else {
            self.report(i18n::text("navigation.rust_file"));
            return Ok(());
        };
        let editor = doc.editor;
        let selection = selection(editor);
        let mut scroll = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        let source = editor_text(editor);
        let position = Position::at(&source, selection.start);
        let uri = file_uri(path);
        let origin = Origin {
            path: path.clone(),
            editor,
            revision: doc.revision,
            selection,
            scroll,
        };
        let scope = self
            .root
            .as_deref()
            .filter(|root| path.ancestors().any(|parent| same_path(parent, root)))
            .unwrap_or(&project);
        let mut documents: HashMap<_, _> = self
            .documents
            .iter()
            .filter(|doc| {
                doc.editor != editor
                    && doc.language == Language::Rust
                    && doc.source_visible()
                    && !doc.is_preview()
                    && doc.modified()
            })
            .filter_map(|doc| {
                let path = doc
                    .path
                    .as_ref()
                    .filter(|path| path.ancestors().any(|parent| same_path(parent, scope)))?;
                Some((file_uri(path), editor_text(doc.editor)))
            })
            .collect();
        documents.insert(uri.clone(), source);
        if self
            .navigation
            .worker
            .as_ref()
            .is_none_or(|(root, _)| !same_path(root, &project))
        {
            let (sender, receiver) = mpsc::channel();
            let window = self.window;
            let program = self.build_tools.program("rust-analyzer.exe");
            let root = project.clone();
            thread::Builder::new()
                .name("maker-rust-navigation".into())
                .spawn(move || serve(window, &root, program.as_deref(), receiver))?;
            self.navigation.worker = Some((project, sender));
        }
        let (reply, pending) = mpsc::channel();
        let sent = self.navigation.worker.as_ref().unwrap().1.send(Query {
            uri,
            position,
            documents,
            reply,
        });
        if sent.is_err() {
            self.navigation.worker = None;
            return Err(io::Error::other(i18n::text("navigation.analyzer_error")));
        }
        self.navigation.pending = Some((origin, pending));
        self.report(i18n::text("navigation.searching"));
        Ok(())
    }

    pub(super) fn complete_definition(&mut self) {
        let Some((origin, pending)) = self.navigation.pending.take() else {
            return;
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                self.navigation.pending = Some((origin, pending));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(io::Error::other(i18n::text("navigation.analyzer_error")))
            }
        };
        if !self.active.is_some_and(|index| {
            let doc = &self.documents[index];
            doc.editor == origin.editor
                && doc.source_visible()
                && doc.revision == origin.revision
                && doc.path.as_deref() == Some(&origin.path)
                && selection(doc.editor) == origin.selection
        }) {
            self.report("");
            return;
        }
        match result {
            Ok(Some(target)) => {
                if let Err(error) = self.jump_definition(origin, target) {
                    self.report(&error.to_string());
                }
            }
            Ok(None) => self.report(i18n::text("navigation.no_definition")),
            Err(error) => self.report(&error.to_string()),
        }
    }

    fn jump_definition(&mut self, origin: Origin, target: Location) -> io::Result<()> {
        self.open_path_with_svg_preview(&target.path, false, None)?;
        if let Some(editor) = self.editor()
            && self.find_open_path(&target.path) == self.active
        {
            let offset = target.position.editor_offset(&editor_text(editor));
            if editor != origin.editor
                || (offset, offset) != (origin.selection.start, origin.selection.end)
            {
                if self.navigation.history.len() == 64 {
                    self.navigation.history.remove(0);
                }
                self.navigation.history.push(origin);
            }
            self.reveal(offset, offset);
            self.queue_session_save();
            self.report("");
        }
        Ok(())
    }

    pub(super) fn return_from_definition(&mut self) -> io::Result<()> {
        if self.navigation.pending.take().is_some() {
            self.report("");
        }
        let Some(origin) = self.navigation.history.pop() else {
            return Ok(());
        };
        self.open_path_with_svg_preview(&origin.path, false, None)?;
        if let Some(editor) = self.editor()
            && self.find_open_path(&origin.path) == self.active
        {
            let size = editor_size(editor) as i32;
            self.reveal(
                origin.selection.start.min(size),
                origin.selection.end.min(size),
            );
            send(
                editor,
                EM_SETSCROLLPOS,
                0,
                &origin.scroll as *const _ as isize,
            );
            self.queue_session_save();
            self.report("");
        }
        Ok(())
    }
}

fn serve(window: Handle, root: &Path, program: Option<&Path>, receiver: mpsc::Receiver<Query>) {
    let mut server = None;
    while let Ok(first) = receiver.recv() {
        let query = receiver.try_iter().last().unwrap_or(first);
        let result = (|| {
            let analyzer = match &mut server {
                Some(analyzer) => analyzer,
                None => server.insert(Server::start(program, root)?),
            };
            analyzer.find(&query)
        })();
        if result
            .as_ref()
            .is_err_and(|error| error.kind() != io::ErrorKind::InvalidInput)
        {
            server = None;
        }
        if query.reply.send(result).is_ok() {
            unsafe { PostMessageW(window, READY, 0, 0) };
        }
    }
}

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    _process: Process,
    input: ChildStdin,
    output: mpsc::Receiver<Value>,
    next_id: u64,
    documents: HashMap<String, (u64, String)>,
}

impl Server {
    fn start(program: Option<&Path>, root: &Path) -> io::Result<Self> {
        let error = || io::Error::other(i18n::text("navigation.analyzer_error"));
        let mut process = Process(
            Command::new(program.ok_or_else(error)?)
                .current_dir(root)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(0x08000000)
                .spawn()
                .map_err(|_| error())?,
        );
        let input = process.0.stdin.take().unwrap();
        let mut output = BufReader::new(process.0.stdout.take().unwrap());
        let (send, receive) = mpsc::channel();
        thread::Builder::new()
            .name("maker-rust-analyzer-output".into())
            .spawn(move || {
                while let Ok(message) = read_message(&mut output) {
                    if (message.get("id").is_some()
                        || message["method"] == "experimental/serverStatus")
                        && send.send(message).is_err()
                    {
                        break;
                    }
                }
            })?;
        let mut server = Self {
            _process: process,
            input,
            output: receive,
            next_id: 0,
            documents: HashMap::new(),
        };
        let uri = file_uri(root);
        server
            .request(
                "initialize",
                json!({
                    "processId": std::process::id(),
                    "rootUri": uri,
                    "initializationOptions": {
                        "checkOnSave": false,
                        "cachePriming": {"enable": false},
                        "files": {"watcher": "server"}
                    },
                    "capabilities": {
                        "general": {"positionEncodings": ["utf-16"]},
                        "textDocument": {"definition": {"linkSupport": true}},
                        "experimental": {"serverStatusNotification": true}
                    },
                    "workspaceFolders": [{"uri": uri, "name": file_name(root)}]
                }),
            )
            .map_err(|_| error())?;
        server.notify("initialized", json!({}))?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Some(message) = server.receive(deadline)? {
            if message["method"] == "experimental/serverStatus"
                && message["params"]["quiescent"] == true
            {
                break;
            }
        }
        Ok(server)
    }

    fn find(&mut self, query: &Query) -> io::Result<Option<Location>> {
        let closed: Vec<_> = self
            .documents
            .keys()
            .filter(|uri| !query.documents.contains_key(*uri))
            .cloned()
            .collect();
        for uri in closed {
            self.notify(
                "textDocument/didClose",
                json!({"textDocument": {"uri": uri}}),
            )?;
            self.documents.remove(&uri);
        }
        for (uri, source) in &query.documents {
            let version = if let Some((version, previous)) = self.documents.get(uri) {
                if previous == source {
                    continue;
                }
                let version = version + 1;
                self.notify(
                    "textDocument/didChange",
                    json!({
                        "textDocument": {"uri": uri, "version": version},
                        "contentChanges": [{"text": source}]
                    }),
                )?;
                version
            } else {
                self.notify("textDocument/didOpen", json!({
                    "textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": source}
                }))?;
                1
            };
            self.documents
                .insert(uri.clone(), (version, source.clone()));
        }
        let params = json!({
            "textDocument": {"uri": query.uri},
            "position": query.position
        });
        let result = self.request("textDocument/definition", params)?;
        Ok(definition(&result))
    }

    fn send(&mut self, message: Value) -> io::Result<()> {
        let bytes = serde_json::to_vec(&message)?;
        write!(self.input, "Content-Length: {}\r\n\r\n", bytes.len())?;
        self.input.write_all(&bytes)?;
        self.input.flush()
    }

    fn notify(&mut self, method: &str, params: Value) -> io::Result<()> {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn receive(&mut self, deadline: Instant) -> io::Result<Option<Value>> {
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Ok(None);
            }
            let message = match self.output.recv_timeout(wait) {
                Ok(message) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(None),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::other(i18n::text("navigation.analyzer_error")));
                }
            };
            if let (Some(id), Some(_)) = (message.get("id"), message.get("method")) {
                self.send(json!({
                    "jsonrpc":"2.0", "id":id,
                    "error": {"code":-32601, "message":"Method not supported"}
                }))?;
            } else {
                return Ok(Some(message));
            }
        }
    }

    fn request(&mut self, method: &str, params: Value) -> io::Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}))?;
        let deadline = Instant::now() + Duration::from_secs(20);
        while let Some(message) = self.receive(deadline)? {
            if message["id"].as_u64() == Some(id) {
                if let Some(error) = message.get("error") {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        error["message"]
                            .as_str()
                            .unwrap_or_else(|| i18n::text("navigation.analyzer_error")),
                    ));
                }
                return Ok(message["result"].clone());
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            i18n::text("navigation.timeout"),
        ))
    }
}

fn read_message(input: &mut impl BufRead) -> io::Result<Value> {
    let mut header = String::new();
    let mut size = None;
    loop {
        header.clear();
        if input.read_line(&mut header)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if header.trim_end().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("Content-Length")
        {
            size = value.trim().parse().ok();
        }
    }
    let mut bytes = vec![
        0;
        size.filter(|&size| size <= 16 * 1024 * 1024)
            .ok_or(io::ErrorKind::InvalidData)?
    ];
    input.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_definition_locations_preserve_utf16_columns_and_windows_paths() {
        let path = Path::new(r"C:\작업 폴더\src\한#글.rs");
        let uri = file_uri(path);
        assert_eq!(terminal::file_url(&uri).as_deref(), Some(path));
        let network = Path::new(r"\\server\share\한 글.rs");
        assert_eq!(
            terminal::file_url(&file_uri(network)).as_deref(),
            Some(network)
        );

        let result = definition(&json!([{
            "targetUri": uri,
            "targetRange": {"start": {"line": 1, "character": 0}},
            "targetSelectionRange": {"start": {"line": 1, "character": 6}}
        }]))
        .unwrap();
        let source = "// 제목\n😀 fn 이름() {}";
        let offset = text::wide_offset(source, source.find("이름").unwrap());
        assert_eq!(result.path, path);
        assert_eq!(result.position.editor_offset(source), offset);
        assert_eq!(Position::at(source, offset), result.position);
    }

    #[test]
    #[ignore = "requires a working rust-analyzer on PATH and a Cargo toolchain"]
    fn rust_definition_shortcuts_follow_unsaved_edits_and_return() -> io::Result<()> {
        let _ole = Ole::init()?;
        let class = "MakerRustDefinitionTest";
        setup(class, window_proc)?;
        chrome::register()?;
        terminal::register()?;
        let window = main_window(class)?;
        let root =
            std::env::temp_dir().join(format!("maker-rust-definition-{}", std::process::id()));
        fs::create_dir(&root)?;
        let result = exercise_definition(window, &root);
        unsafe { DestroyWindow(window) };
        fs::remove_dir_all(&root)?;
        result
    }

    fn exercise_definition(window: Handle, root: &Path) -> io::Result<()> {
        let src = root.join("src");
        fs::create_dir(&src)?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"maker_navigation_test\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )?;
        fs::write(
            root.join("rust-analyzer.toml"),
            "[cargo.buildScripts]\nenable = false\n[procMacro]\nenable = false\n",
        )?;
        let target = src.join("helper.rs");
        let origin = src.join("main.rs");
        let saved_main = "mod helper;\nfn main() { helper::value(); }\n";
        let saved_helper = "pub fn value() {}\n";
        fs::write(&origin, saved_main)?;
        fs::write(&target, saved_helper)?;

        let mut app = App::new(window)?;
        app.open_path(&origin)?;
        let start = app.editor().unwrap();
        let seek =
            |source: &str, symbol: &str| text::wide_offset(source, source.find(symbol).unwrap());
        let cursor = seek(saved_main, "value");
        select(start, cursor, cursor);
        assert!(app.keyboard(start, 0x7b, KeyModifiers::default()));

        let wait_for_definition = |app: &mut App| {
            let deadline = Instant::now() + Duration::from_secs(35);
            while app.navigation.pending.is_some() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(15));
                app.complete_definition();
            }
            assert_eq!(
                app.active,
                app.find_open_path(&target),
                "{}",
                caption(app.status)
            );
        };
        wait_for_definition(&mut app);
        let destination = app.editor().unwrap();
        assert_eq!(selection(destination).start, seek(saved_helper, "value"));
        let back = KeyModifiers {
            alt: true,
            ..KeyModifiers::default()
        };
        assert!(app.keyboard(destination, 0x25, back));
        assert_eq!(app.editor(), Some(start));
        assert_eq!(selection(start).start, cursor);

        let edited_main = "mod helper;\nfn main() { /* 😀 */ helper::changed(); }\n";
        let edited_helper = "// unsaved\npub fn changed() {}\n";
        set_editor_text(start, edited_main);
        app.changed(start);
        set_editor_text(destination, edited_helper);
        app.changed(destination);
        let cursor = seek(edited_main, "changed");
        select(start, cursor, cursor);
        assert!(app.keyboard(start, 0x7b, KeyModifiers::default()));
        wait_for_definition(&mut app);
        assert_eq!(selection(destination).start, seek(edited_helper, "changed"));
        assert!(app.keyboard(destination, 0x25, back));
        assert_eq!(app.editor(), Some(start));
        assert_eq!(selection(start).start, cursor);
        assert_eq!(fs::read_to_string(&origin)?, saved_main);
        assert_eq!(fs::read_to_string(&target)?, saved_helper);
        Ok(())
    }
}
