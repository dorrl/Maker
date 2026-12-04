use super::*;
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Write},
    os::windows::ffi::OsStringExt,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    ptr::null_mut,
};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetPackagesByPackageFamily(
        family: *const u16,
        count: *mut u32,
        names: *mut *mut u16,
        length: *mut u32,
        buffer: *mut u16,
    ) -> i32;
    fn GetPackagePathByFullName(name: *const u16, length: *mut u32, path: *mut u16) -> i32;
}

const INSUFFICIENT_BUFFER: i32 = 122;

pub(super) enum Event {
    Message(Value),
    Closed(Option<io::Error>),
}

pub(super) struct Connection {
    sender: mpsc::Sender<Value>,
    pub events: mpsc::Receiver<Event>,
}

impl Connection {
    #[cfg(test)]
    pub fn test_pair() -> (Self, mpsc::Receiver<Value>, mpsc::Sender<Event>) {
        let (sender, requests) = mpsc::channel();
        let (replies, events) = mpsc::channel();
        (Self { sender, events }, requests, replies)
    }

    pub fn start(root: PathBuf) -> io::Result<Self> {
        let (sender, outgoing) = mpsc::channel();
        let (incoming, events) = mpsc::channel();
        thread::Builder::new()
            .name("maker-codex".into())
            .spawn(move || {
                if let Err(error) = run(&root, outgoing, &incoming) {
                    let _ = incoming.send(Event::Closed(Some(error)));
                }
            })?;
        Ok(Self { sender, events })
    }

    pub fn send(&self, message: Value) -> io::Result<()> {
        self.sender
            .send(message)
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

fn run(
    root: &Path,
    outgoing: mpsc::Receiver<Value>,
    incoming: &mpsc::Sender<Event>,
) -> io::Result<()> {
    let mut child = Command::new(executable()?)
        .args(["app-server", "--listen", "stdio://"])
        .current_dir(root)
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdin = child.stdin.take().expect("piped Codex stdin");
    let stdout = child.stdout.take().expect("piped Codex stdout");
    let output = incoming.clone();
    let reader = thread::Builder::new()
        .name("maker-codex-output".into())
        .spawn(move || {
            let result = read_messages(BufReader::new(stdout), &output);
            let _ = output.send(Event::Closed(result.err()));
        });
    let result = reader.and_then(|_| {
        for message in outgoing {
            serde_json::to_writer(&mut stdin, &message)?;
            stdin.write_all(b"\n")?;
            stdin.flush()?;
        }
        Ok(())
    });
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn executable() -> io::Result<PathBuf> {
    if let Some(program) = std::env::var_os("MAKER_CODEX_PATH") {
        let path = PathBuf::from(program);
        if path.is_absolute() {
            return Ok(path);
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "MAKER_CODEX_PATH must be an absolute path",
        ));
    }

    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("codex.exe"))
        .find(|path| path.is_file())
        .or_else(bundled_executable)
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
}

fn bundled_executable() -> Option<PathBuf> {
    let family: Vec<_> = "OpenAI.Codex_2p2nqsd0c76g0"
        .encode_utf16()
        .chain([0])
        .collect();
    let (mut count, mut length) = (0, 0);
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            null_mut(),
            &mut length,
            null_mut(),
        )
    };
    if result != INSUFFICIENT_BUFFER {
        return None;
    }
    let mut names = vec![null_mut(); count as usize];
    let mut buffer = vec![0; length as usize];
    let result = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            names.as_mut_ptr(),
            &mut length,
            buffer.as_mut_ptr(),
        )
    };
    if result != 0 {
        return None;
    }
    names
        .into_iter()
        .take(count as usize)
        .filter(|name| !name.is_null())
        .find_map(|name| {
            let mut length = 0;
            if unsafe { GetPackagePathByFullName(name, &mut length, null_mut()) }
                != INSUFFICIENT_BUFFER
            {
                return None;
            }
            let mut path = vec![0; length as usize];
            if unsafe { GetPackagePathByFullName(name, &mut length, path.as_mut_ptr()) } != 0 {
                return None;
            }
            let end = path
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(path.len());
            let program =
                PathBuf::from(OsString::from_wide(&path[..end])).join("app/resources/codex.exe");
            program.is_file().then_some(program)
        })
}

fn read_messages(reader: impl BufRead, incoming: &mpsc::Sender<Event>) -> io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        if !line.trim().is_empty()
            && incoming
                .send(Event::Message(serde_json::from_str(&line)?))
                .is_err()
        {
            break;
        }
    }
    Ok(())
}
