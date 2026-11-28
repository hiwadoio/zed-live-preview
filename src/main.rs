use serde_json::{json, Value};
use std::collections::{hash_map::DefaultHasher, HashMap};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

const HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 5500;
const COMMANDS: &[&str] = &[
    "live-preview.start",
    "live-preview.stop",
    "live-preview.restart",
    "live-preview.toggle",
    "live-preview.open",
    "live-preview.status",
];

struct ServerHandle {
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<io::Result<()>>>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--serve") {
        let root = args
            .get(2)
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap());
        let port = args
            .get(3)
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_PORT);
        if let Err(error) = serve(&root, port) {
            eprintln!("Live Preview server error: {error}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = run_lsp() {
        eprintln!("Live Preview LSP error: {error}");
        std::process::exit(1);
    }
}

fn run_lsp() -> io::Result<()> {
    let stdin = io::stdin();
    let mut input = BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut output = stdout.lock();
    let mut root: Option<PathBuf> = None;
    let mut servers: HashMap<PathBuf, ServerHandle> = HashMap::new();
    while let Some(message) = read_lsp_message(&mut input)? {
        let id = message.get("id").cloned();
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => {
                root = params
                    .get("rootUri")
                    .and_then(Value::as_str)
                    .and_then(uri_to_path)
                    .or_else(|| {
                        params
                            .get("rootPath")
                            .and_then(Value::as_str)
                            .map(PathBuf::from)
                    })
                    .or_else(|| {
                        params
                            .get("workspaceFolders")
                            .and_then(Value::as_array)
                            .and_then(|folders| folders.first())
                            .and_then(|folder| folder.get("uri"))
                            .and_then(Value::as_str)
                            .and_then(uri_to_path)
                    });
                if let Some(id) = id {
                    write_lsp_message(
                        &mut output,
                        &json!({"jsonrpc":"2.0","id":id,"result":{
                            "capabilities":{
                                "textDocumentSync":1,
                                "codeActionProvider":true,
                                "executeCommandProvider":{"commands":COMMANDS}
                            },
                            "serverInfo":{"name":"live-preview-lsp","version":"0.1.2"}
                        }}),
                    )?;
                }
            }
            "initialized"
            | "$/cancelRequest"
            | "textDocument/didOpen"
            | "textDocument/didChange"
            | "textDocument/didClose" => {}
            "textDocument/codeAction" => {
                if let Some(id) = id {
                    let project = root.clone().or_else(|| {
                        params
                            .pointer("/textDocument/uri")
                            .and_then(Value::as_str)
                            .and_then(uri_to_path)
                            .and_then(|file| file.parent().map(Path::to_path_buf))
                    });
                    let result = project
                        .map(|path| code_actions(&path))
                        .unwrap_or_else(|| json!([]));
                    write_lsp_message(
                        &mut output,
                        &json!({"jsonrpc":"2.0","id":id,"result":result}),
                    )?;
                }
            }
            "workspace/executeCommand" => {
                if let Some(id) = id {
                    let command = params.get("command").and_then(Value::as_str).unwrap_or("");
                    let project = params
                        .get("arguments")
                        .and_then(Value::as_array)
                        .and_then(|args| args.first())
                        .and_then(Value::as_str)
                        .and_then(uri_to_path)
                        .or_else(|| root.clone());
                    let result = project
                        .map(|path| execute(command, &path, &mut servers))
                        .unwrap_or_else(|| "No project root was provided".into());
                    let message_type = if result.starts_with("Could not")
                        || result.starts_with("No project")
                        || result.starts_with("Unknown command")
                    {
                        1
                    } else {
                        3
                    };
                    write_lsp_message(
                        &mut output,
                        &json!({"jsonrpc":"2.0","method":"window/showMessage","params":{"type":message_type,"message":result.clone()}}),
                    )?;
                    write_lsp_message(
                        &mut output,
                        &json!({"jsonrpc":"2.0","id":id,"result":result}),
                    )?;
                }
            }
            "shutdown" => {
                if let Some(id) = id {
                    write_lsp_message(
                        &mut output,
                        &json!({"jsonrpc":"2.0","id":id,"result":null}),
                    )?;
                }
            }
            "exit" => break,
            _ => {
                if let Some(id) = id {
                    write_lsp_message(
                        &mut output,
                        &json!({"jsonrpc":"2.0","id":id,"result":null}),
                    )?;
                }
            }
        }
    }
    for (root, server) in servers.drain() {
        server.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = server.worker {
            let _ = worker.join();
        }
        let _ = fs::remove_file(state_path(&root));
    }
    Ok(())
}

fn read_lsp_message(reader: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let Some(length) = length else {
        return Ok(None);
    };
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn write_lsp_message(writer: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(io::Error::other)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?;
    let mut decoded = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = u8::from_str_radix(&raw[i + 1..i + 3], 16) {
                decoded.push(hex);
                i += 3;
                continue;
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8_lossy(&decoded).into_owned();
    #[cfg(windows)]
    {
        let decoded = decoded.trim_start_matches('/').replace('/', "\\");
        Some(PathBuf::from(decoded))
    }
    #[cfg(not(windows))]
    {
        Some(PathBuf::from(decoded))
    }
}

fn code_actions(root: &Path) -> Value {
    let running = current_port(root).is_some();
    let mut actions = vec![command_action(
        if running {
            "Open Live Preview in Browser"
        } else {
            "Start Live Preview"
        },
        if running {
            "live-preview.open"
        } else {
            "live-preview.start"
        },
        root,
    )];
    actions.push(command_action(
        "Restart Live Preview",
        "live-preview.restart",
        root,
    ));
    actions.push(command_action(
        "Stop Live Preview",
        "live-preview.stop",
        root,
    ));
    if running {
        actions.push(command_action(
            "Show Live Preview Status",
            "live-preview.status",
            root,
        ));
    }
    Value::Array(actions)
}

fn command_action(title: &str, command: &str, root: &Path) -> Value {
    json!({
        "title": title,
        "kind": "quickfix",
        "command": {"title": title, "command": command, "arguments": [path_to_uri(root)]}
    })
}

fn path_to_uri(path: &Path) -> String {
    let value = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/:".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    #[cfg(windows)]
    {
        format!("file:///{}", encoded.trim_start_matches('/'))
    }
    #[cfg(not(windows))]
    {
        format!("file://{encoded}")
    }
}

fn execute(command: &str, root: &Path, servers: &mut HashMap<PathBuf, ServerHandle>) -> String {
    match command {
        "live-preview.start" => start_server(root, servers),
        "live-preview.stop" => stop_server(root, servers),
        "live-preview.toggle" => {
            if current_port(root).is_some() {
                stop_server(root, servers)
            } else {
                start_server(root, servers)
            }
        }
        "live-preview.restart" => {
            let _ = stop_server(root, servers);
            start_server(root, servers)
        }
        "live-preview.open" => match current_port(root) {
            Some(port) => {
                open_browser(port);
                format!("Opened http://{HOST}:{port}/")
            }
            None => start_server(root, servers),
        },
        "live-preview.status" => match current_port(root) {
            Some(port) => format!("Live Preview is running at http://{HOST}:{port}/"),
            None => "Live Preview is stopped".into(),
        },
        _ => format!("Unknown command: {command}"),
    }
}

fn state_path(root: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let root = canonical_root.to_string_lossy();
    #[cfg(windows)]
    root.to_lowercase().hash(&mut hasher);
    #[cfg(not(windows))]
    root.hash(&mut hasher);
    std::env::temp_dir()
        .join("live-preview")
        .join(format!("{:016x}.json", hasher.finish()))
}

fn current_port(root: &Path) -> Option<u16> {
    let state: Value = serde_json::from_slice(&fs::read(state_path(root)).ok()?).ok()?;
    let port = state.get("port")?.as_u64()? as u16;
    TcpStream::connect((HOST, port)).ok().map(|_| port)
}

fn start_server(root: &Path, servers: &mut HashMap<PathBuf, ServerHandle>) -> String {
    if let Some(port) = current_port(root) {
        open_browser(port);
        return format!("Live Preview is already running at http://{HOST}:{port}/");
    }
    let root = match fs::canonicalize(root) {
        Ok(path) => path,
        Err(error) => return format!("Could not find project directory: {error}"),
    };
    if let Some(mut server) = servers.remove(&root) {
        server.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = server.worker.take() {
            let _ = worker.join();
        }
    }
    let (listener, port) = match bind_listener(DEFAULT_PORT) {
        Ok(result) => result,
        Err(error) => return format!("Could not start Live Preview: {error}"),
    };
    let state_file = state_path(&root);
    if let Some(parent) = state_file.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            return format!("Could not create Live Preview state directory: {error}");
        }
    }
    if let Err(error) = fs::write(
        &state_file,
        serde_json::to_vec(&json!({"pid":std::process::id(),"port":port})).unwrap(),
    ) {
        return format!("Could not write Live Preview state: {error}");
    }
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let worker_root = root.clone();
    let worker = thread::spawn(move || run_server(listener, worker_root, worker_stop));
    servers.insert(
        root,
        ServerHandle {
            stop,
            worker: Some(worker),
        },
    );
    open_browser(port);
    format!("Live Preview started at http://{HOST}:{port}/")
}

fn stop_server(root: &Path, servers: &mut HashMap<PathBuf, ServerHandle>) -> String {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let state_file = state_path(&root);
    if let Some(server) = servers.remove(&root) {
        server.stop.store(true, Ordering::SeqCst);
        let stopped = server
            .worker
            .map(|worker| worker.join().is_ok())
            .unwrap_or(true);
        let _ = fs::remove_file(state_file);
        return if stopped {
            "Live Preview stopped".into()
        } else {
            "Live Preview server stopped after an internal error".into()
        };
    }
    let state: Value = match fs::read(&state_file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    {
        Some(value) => value,
        None => return "Live Preview is already stopped".into(),
    };
    let pid = state.get("pid").and_then(Value::as_u64).unwrap_or(0);
    if pid == u64::from(std::process::id()) {
        let _ = fs::remove_file(state_file);
        return "Live Preview is stopped".into();
    }
    #[cfg(windows)]
    let result = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    #[cfg(not(windows))]
    let result = Command::new("kill").arg(pid.to_string()).status();
    let _ = fs::remove_file(state_file);
    match result {
        Ok(_) => "Live Preview stopped".into(),
        Err(error) => format!("Could not stop Live Preview: {error}"),
    }
}

fn open_browser(port: u16) {
    if std::env::var_os("LIVE_PREVIEW_NO_BROWSER").as_deref() == Some(std::ffi::OsStr::new("1")) {
        return;
    }
    let url = format!("http://{HOST}:{port}/");
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", "", &url]);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(&url);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(&url);
        command
    };
    let _ = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn serve(root: &Path, requested_port: u16) -> io::Result<()> {
    let root = fs::canonicalize(root)?;
    let (listener, port) = bind_listener(requested_port)?;
    let state = state_path(&root);
    if let Some(parent) = state.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        &state,
        serde_json::to_vec(&json!({"pid":std::process::id(),"port":port})).unwrap(),
    )?;
    let result = run_server(listener, root, Arc::new(AtomicBool::new(false)));
    let _ = fs::remove_file(state);
    result
}

fn bind_listener(requested_port: u16) -> io::Result<(TcpListener, u16)> {
    let preferred = (requested_port..=requested_port.saturating_add(10)).find_map(|port| {
        TcpListener::bind((HOST, port))
            .ok()
            .map(|listener| (listener, port))
    });
    let (listener, port) = match preferred {
        Some(bound) => bound,
        None => {
            let listener = TcpListener::bind((HOST, 0))?;
            let port = listener.local_addr()?.port();
            (listener, port)
        }
    };
    listener.set_nonblocking(true)?;
    Ok((listener, port))
}

fn run_server(listener: TcpListener, root: PathBuf, stop: Arc<AtomicBool>) -> io::Result<()> {
    let clients: Arc<Mutex<Vec<mpsc::Sender<()>>>> = Arc::new(Mutex::new(Vec::new()));
    let watch_clients = Arc::clone(&clients);
    let watch_root = root.clone();
    let watch_stop = Arc::clone(&stop);
    let watcher = thread::spawn(move || watch_files(watch_root, watch_clients, watch_stop));
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _address)) => {
                let root = root.clone();
                let clients = Arc::clone(&clients);
                thread::spawn(move || {
                    let _ = handle_http(stream, root, clients);
                });
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(40))
            }
            Err(error) => return Err(error),
        }
    }
    let _ = watcher.join();
    Ok(())
}

fn watch_files(root: PathBuf, clients: Arc<Mutex<Vec<mpsc::Sender<()>>>>, stop: Arc<AtomicBool>) {
    let mut previous = snapshot(&root);
    while !stop.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(700));
        let current = snapshot(&root);
        if current != previous {
            previous = current;
            clients
                .lock()
                .unwrap()
                .retain(|client| client.send(()).is_ok());
        }
    }
}

fn snapshot(root: &Path) -> HashMap<PathBuf, (u64, Option<SystemTime>)> {
    let mut files = HashMap::new();
    collect_files(root, root, &mut files);
    files
}

fn collect_files(root: &Path, dir: &Path, files: &mut HashMap<PathBuf, (u64, Option<SystemTime>)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let relative = path.strip_prefix(root).unwrap_or(&path);
        if relative.components().any(|component| matches!(component, Component::Normal(name) if [".git", "node_modules", ".zed", ".live-preview"].iter().any(|ignored| name.to_string_lossy() == *ignored))) { continue; }
        if let Ok(metadata) = entry.metadata() {
            if metadata.is_dir() {
                collect_files(root, &path, files);
            } else if metadata.is_file() {
                files.insert(path, (metadata.len(), metadata.modified().ok()));
            }
        }
    }
}

fn handle_http(
    mut stream: TcpStream,
    root: PathBuf,
    clients: Arc<Mutex<Vec<mpsc::Sender<()>>>>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/").split('?').next().unwrap_or("/");
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
    }
    if target == "/__live_preview_events" {
        let (sender, receiver) = mpsc::channel();
        clients.lock().unwrap().push(sender);
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nTransfer-Encoding: chunked\r\n\r\n")?;
        write_chunk(&mut stream, b": connected\n\n")?;
        loop {
            match receiver.recv_timeout(Duration::from_secs(15)) {
                Ok(()) => write_chunk(&mut stream, b"data: reload\n\n")?,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    write_chunk(&mut stream, b": keepalive\n\n")?
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        return Ok(());
    }
    if method != "GET" && method != "HEAD" {
        return respond(
            &mut stream,
            405,
            "text/plain",
            b"Method not allowed",
            method == "HEAD",
        );
    }
    let decoded = percent_decode(target.trim_start_matches('/'));
    let candidate = root.join(decoded);
    let path = match fs::canonicalize(candidate) {
        Ok(path) => path,
        Err(_) => {
            return respond(
                &mut stream,
                404,
                "text/plain",
                b"Not found",
                method == "HEAD",
            )
        }
    };
    if !path.starts_with(&root) {
        return respond(
            &mut stream,
            403,
            "text/plain",
            b"Forbidden",
            method == "HEAD",
        );
    }
    if path.is_dir() {
        let index = [path.join("index.html"), path.join("index.htm")]
            .into_iter()
            .find(|path| path.is_file());
        if let Some(index) = index {
            return send_file(&mut stream, &index, method == "HEAD");
        }
        return send_listing(&mut stream, &root, &path, method == "HEAD");
    }
    send_file(&mut stream, &path, method == "HEAD")
}

fn send_file(stream: &mut TcpStream, path: &Path, head: bool) -> io::Result<()> {
    let mut body = fs::read(path)?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let content_type = match extension.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "webp" => "image/webp",
        "txt" => "text/plain; charset=utf-8",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };
    if extension == "html" || extension == "htm" {
        let html = String::from_utf8_lossy(&body);
        let script = b"<script>(function(){var e=new EventSource('/__live_preview_events');e.onmessage=function(){location.reload()}})();</script>";
        let injected = if let Some(index) = html.to_ascii_lowercase().rfind("</body>") {
            let mut result = html[..index].as_bytes().to_vec();
            result.extend_from_slice(script);
            result.extend_from_slice(html[index..].as_bytes());
            result
        } else {
            let mut result = body;
            result.extend_from_slice(script);
            result
        };
        body = injected;
    }
    respond(stream, 200, content_type, &body, head)
}

fn send_listing(stream: &mut TcpStream, root: &Path, dir: &Path, head: bool) -> io::Result<()> {
    let mut body = String::from("<!doctype html><meta charset=\"utf-8\"><title>Live Preview</title><h1>Project files</h1><ul>");
    if let Ok(entries) = fs::read_dir(dir) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            if [".git", "node_modules", ".zed", ".live-preview"].contains(&name.as_str()) {
                continue;
            }
            let is_dir = entry.path().is_dir();
            let label = html_escape(&format!("{}{}", name, if is_dir { "/" } else { "" }));
            let href = format!("{}{}", percent_encode(&name), if is_dir { "/" } else { "" });
            body.push_str(&format!("<li><a href=\"{href}\">{label}</a></li>"));
        }
    }
    body.push_str("</ul><script>(function(){var e=new EventSource('/__live_preview_events');e.onmessage=function(){location.reload()}})();</script>");
    let _ = root;
    respond(
        stream,
        200,
        "text/html; charset=utf-8",
        body.as_bytes(),
        head,
    )
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    head: bool,
) -> io::Result<()> {
    let label = match status {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    write!(stream, "HTTP/1.1 {status} {label}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
    if !head {
        stream.write_all(body)?;
    }
    Ok(())
}

fn write_chunk(stream: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
    write!(stream, "{:X}\r\n", bytes.len())?;
    stream.write_all(bytes)?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&input[i + 1..i + 3], 16) {
                output.push(value);
                i += 3;
                continue;
            }
        }
        output.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&output).replace('/', std::path::MAIN_SEPARATOR_STR)
}

fn percent_encode(input: &str) -> String {
    let mut output = String::new();
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

