use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result, ensure};

const MAX_HEADER_BYTES: usize = 16 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const WORKER_COUNT: usize = 4;
const QUEUE_CAPACITY: usize = 32;
const TOKEN_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub struct MediaServer {
    base_url: String,
    state: Arc<ServerState>,
    shutdown: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
    workers: Vec<JoinHandle<()>>,
}

struct ServerState {
    roots: Vec<PathBuf>,
    port: u16,
    registry: Mutex<HashMap<String, PathBuf>>,
    by_path: Mutex<HashMap<PathBuf, String>>,
}

struct Request {
    method: String,
    target: String,
    version: String,
    host: Option<String>,
    range: Option<String>,
}

enum RequestError {
    Io(io::Error),
    BadRequest,
    HeadersTooLarge,
}

#[derive(Clone, Copy)]
struct ByteRange {
    start: u64,
    length: u64,
}

impl MediaServer {
    #[cfg(test)]
    pub fn start(root: &Path) -> Result<Self> {
        Self::start_with_roots(&[root.to_path_buf()])
    }

    /// Starts the server with several allowed cache roots. Only files inside
    /// one of these trees can be registered, keeping the database and other
    /// app data out of reach even if a token leaks.
    pub fn start_with_roots(roots: &[PathBuf]) -> Result<Self> {
        ensure!(!roots.is_empty(), "媒体根路径不能为空");
        let mut canonical_roots = Vec::with_capacity(roots.len());
        for root in roots {
            let canonical = fs::canonicalize(root)
                .with_context(|| format!("无法解析媒体目录: {}", root.display()))?;
            ensure!(
                canonical.is_dir(),
                "媒体根路径不是目录: {}",
                canonical.display()
            );
            canonical_roots.push(canonical);
        }

        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).context("无法绑定本地媒体服务器")?;
        let local_addr = listener.local_addr().context("无法读取本地服务器地址")?;
        listener
            .set_nonblocking(true)
            .context("无法设置非阻塞监听")?;

        let state = Arc::new(ServerState {
            roots: canonical_roots,
            port: local_addr.port(),
            registry: Mutex::new(HashMap::new()),
            by_path: Mutex::new(HashMap::new()),
        });
        let shutdown = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        let receiver = Arc::new(Mutex::new(receiver));
        let mut workers = Vec::with_capacity(WORKER_COUNT);

        for _ in 0..WORKER_COUNT {
            let state = Arc::clone(&state);
            let receiver = Arc::clone(&receiver);
            let worker_shutdown = Arc::clone(&shutdown);
            match thread::Builder::new()
                .name("media-server-worker".into())
                .spawn(move || worker_loop(receiver, state, worker_shutdown))
            {
                Ok(worker) => workers.push(worker),
                Err(error) => {
                    shutdown.store(true, Ordering::Release);
                    for worker in workers {
                        let _ = worker.join();
                    }
                    return Err(error).context("无法启动媒体服务器线程");
                }
            }
        }

        let accept_shutdown = Arc::clone(&shutdown);
        let accept_thread = match thread::Builder::new()
            .name("media-server-accept".into())
            .spawn(move || accept_loop(listener, sender, accept_shutdown))
        {
            Ok(thread) => thread,
            Err(error) => {
                shutdown.store(true, Ordering::Release);
                for worker in workers {
                    let _ = worker.join();
                }
                return Err(error).context("无法启动媒体服务器监听线程");
            }
        };

        Ok(Self {
            base_url: format!(
                "http://{}",
                SocketAddr::new(local_addr.ip(), local_addr.port())
            ),
            state,
            shutdown,
            accept_thread: Some(accept_thread),
            workers,
        })
    }

    pub fn register(&self, path: &Path) -> Result<String> {
        let canonical = fs::canonicalize(path).context("无法解析媒体文件")?;
        ensure!(canonical.is_file(), "注册路径不是文件");
        ensure!(
            self.state
                .roots
                .iter()
                .any(|root| canonical.starts_with(root)),
            "媒体文件位于允许的缓存目录之外"
        );

        // Reuse the token for a path that is already registered so long
        // reading sessions do not grow the registry without bound.
        if let Ok(by_path) = self.state.by_path() {
            if let Some(token) = by_path.get(&canonical) {
                return Ok(token.clone());
            }
        }

        loop {
            let token = random_token()?;
            let mut registry = self.state.registry()?;
            if !registry.contains_key(&token) {
                registry.insert(token.clone(), canonical.clone());
                drop(registry);
                if let Ok(mut by_path) = self.state.by_path() {
                    by_path.insert(canonical, token.clone());
                }
                return Ok(token);
            }
        }
    }

    pub fn url(&self, token: &str) -> String {
        format!("{}/media/{}", self.base_url, token)
    }

    fn serve(stream: TcpStream, state: &ServerState) {
        let mut stream = stream;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_nodelay(true);

        let request = match read_request(&mut stream) {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(RequestError::BadRequest) => {
                write_error(&mut stream, 400, "Bad Request", None, false);
                return;
            }
            Err(RequestError::HeadersTooLarge) => {
                write_error(
                    &mut stream,
                    431,
                    "Request Header Fields Too Large",
                    None,
                    false,
                );
                return;
            }
            Err(RequestError::Io(error)) => {
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) {
                    write_error(&mut stream, 408, "Request Timeout", None, false);
                }
                return;
            }
        };

        let head = request.method == "HEAD";
        if request.version == "HTTP/1.1" && request.host.is_none() {
            write_error(&mut stream, 400, "Bad Request", None, false);
            return;
        }
        if request
            .host
            .as_deref()
            .is_some_and(|host| !valid_host(host, state))
        {
            write_error(&mut stream, 400, "Bad Request", None, false);
            return;
        }
        if !matches!(request.method.as_str(), "GET" | "HEAD") {
            write_error(&mut stream, 405, "Method Not Allowed", None, true);
            return;
        }

        let Some(token) = request.target.strip_prefix("/media/") else {
            write_error(&mut stream, 404, "Not Found", None, false);
            return;
        };
        if token.is_empty() || token.contains('/') || token.contains('?') || token.contains('#') {
            write_error(&mut stream, 404, "Not Found", None, false);
            return;
        }

        let path = match state.registry() {
            Ok(registry) => registry.get(token).cloned(),
            Err(_) => None,
        };
        let Some(path) = path else {
            write_error(&mut stream, 404, "Not Found", None, false);
            return;
        };
        let Ok(mut file) = File::open(&path) else {
            write_error(&mut stream, 404, "Not Found", None, false);
            return;
        };
        let Ok(metadata) = file.metadata() else {
            write_error(&mut stream, 404, "Not Found", None, false);
            return;
        };
        if !metadata.is_file() {
            write_error(&mut stream, 404, "Not Found", None, false);
            return;
        }
        let size = metadata.len();
        let content_type = content_type(&path);

        let range = match request.range.as_deref() {
            Some(value) => match parse_range(value, size) {
                Ok(range) => Some(range),
                Err(()) => {
                    write_error(&mut stream, 416, "Range Not Satisfiable", Some(size), false);
                    return;
                }
            },
            None => None,
        };

        let (status, length, content_range) = match range {
            Some(range) => (
                "206 Partial Content",
                range.length,
                Some(format!(
                    "bytes {}-{}/{}",
                    range.start,
                    range.start + range.length - 1,
                    size
                )),
            ),
            None => ("200 OK", size, None),
        };
        write_headers(
            &mut stream,
            status,
            content_type,
            length,
            content_range.as_deref(),
        );

        if !head {
            if let Some(range) = range {
                let _ = file.seek(io::SeekFrom::Start(range.start));
                let _ = io::copy(&mut file.take(length), &mut stream);
            } else {
                let _ = io::copy(&mut file, &mut stream);
            }
        }
    }
}

impl ServerState {
    fn registry(&self) -> Result<MutexGuard<'_, HashMap<String, PathBuf>>> {
        self.registry
            .lock()
            .map_err(|_| anyhow::anyhow!("媒体注册表锁已损坏"))
    }

    fn by_path(&self) -> Result<MutexGuard<'_, HashMap<PathBuf, String>>> {
        self.by_path
            .lock()
            .map_err(|_| anyhow::anyhow!("媒体路径索引锁已损坏"))
    }
}

impl Drop for MediaServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(thread) = self.accept_thread.take() {
            let _ = thread.join();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn accept_loop(listener: TcpListener, sender: SyncSender<TcpStream>, shutdown: Arc<AtomicBool>) {
    while !shutdown.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => {
                if sender.try_send(stream).is_err() {
                    continue;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn worker_loop(
    receiver: Arc<Mutex<Receiver<TcpStream>>>,
    state: Arc<ServerState>,
    shutdown: Arc<AtomicBool>,
) {
    loop {
        if shutdown.load(Ordering::Acquire) {
            return;
        }
        let stream = match receiver.lock() {
            Ok(receiver) => receiver.recv_timeout(Duration::from_millis(50)),
            Err(_) => return,
        };
        match stream {
            Ok(stream) => MediaServer::serve(stream, &state),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn read_request(stream: &mut TcpStream) -> std::result::Result<Option<Request>, RequestError> {
    let mut bytes = Vec::with_capacity(1024);
    let mut buffer = [0_u8; 2048];
    let header_end = loop {
        if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            if index + 4 > MAX_HEADER_BYTES {
                return Err(RequestError::HeadersTooLarge);
            }
            break index;
        }
        if bytes.len() >= MAX_HEADER_BYTES {
            return Err(RequestError::HeadersTooLarge);
        }
        let read = stream.read(&mut buffer).map_err(RequestError::Io)?;
        if read == 0 {
            return if bytes.is_empty() {
                Ok(None)
            } else {
                Err(RequestError::BadRequest)
            };
        }
        bytes.extend_from_slice(&buffer[..read]);
    };

    let text = std::str::from_utf8(&bytes[..header_end]).map_err(|_| RequestError::BadRequest)?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next().ok_or(RequestError::BadRequest)?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or(RequestError::BadRequest)?;
    let target = parts.next().ok_or(RequestError::BadRequest)?;
    let version = parts.next().ok_or(RequestError::BadRequest)?;
    if parts.next().is_some()
        || !is_token(method.as_bytes())
        || target.is_empty()
        || target.bytes().any(|byte| byte <= b' ' || byte == 0x7f)
        || !target.starts_with('/')
        || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
    {
        return Err(RequestError::BadRequest);
    }

    let mut host = None;
    let mut range = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(RequestError::BadRequest)?;
        if !is_token(name.as_bytes()) {
            return Err(RequestError::BadRequest);
        }
        let value = value.trim_matches([' ', '\t']);
        if value
            .chars()
            .any(|ch| ch == '\r' || ch == '\n' || (ch.is_ascii_control() && ch != '\t'))
        {
            return Err(RequestError::BadRequest);
        }
        match name.to_ascii_lowercase().as_str() {
            "host" if host.is_some() => return Err(RequestError::BadRequest),
            "host" => host = Some(value.to_owned()),
            "range" if range.is_some() => return Err(RequestError::BadRequest),
            "range" => range = Some(value.to_owned()),
            _ => {}
        }
    }

    Ok(Some(Request {
        method: method.to_owned(),
        target: target.to_owned(),
        version: version.to_owned(),
        host,
        range,
    }))
}

fn is_token(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.iter().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn valid_host(host: &str, state: &ServerState) -> bool {
    let port = state.port;
    let host = host.trim_matches([' ', '\t']);
    !host.is_empty()
        && host.bytes().all(|byte| byte > b' ' && byte != 0x7f)
        && (host.eq_ignore_ascii_case(&format!("127.0.0.1:{port}"))
            || host.eq_ignore_ascii_case(&format!("localhost:{port}")))
}

fn parse_range(value: &str, size: u64) -> std::result::Result<ByteRange, ()> {
    let value = value.trim_matches([' ', '\t']);
    let Some(spec) = value.strip_prefix("bytes=") else {
        return Err(());
    };
    if spec.is_empty() || spec.contains(',') || size == 0 {
        return Err(());
    }

    if let Some(suffix) = spec.strip_prefix('-') {
        if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(());
        }
        let length = suffix.parse::<u64>().map_err(|_| ())?;
        if length == 0 {
            return Err(());
        }
        let length = length.min(size);
        return Ok(ByteRange {
            start: size - length,
            length,
        });
    }

    let (start, end) = spec.split_once('-').ok_or(())?;
    if start.is_empty()
        || !start.bytes().all(|byte| byte.is_ascii_digit())
        || !end.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(());
    }
    let start = start.parse::<u64>().map_err(|_| ())?;
    if start >= size {
        return Err(());
    }
    let length = if end.is_empty() {
        size - start
    } else {
        let end = end.parse::<u64>().map_err(|_| ())?;
        if end < start {
            return Err(());
        }
        end.min(size - 1) - start + 1
    };
    Ok(ByteRange { start, length })
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) if extension.eq_ignore_ascii_case("mp3") => "audio/mpeg",
        Some(extension) if extension.eq_ignore_ascii_case("wav") => "audio/wav",
        Some(extension) if extension.eq_ignore_ascii_case("ogg") => "audio/ogg",
        Some(extension) if extension.eq_ignore_ascii_case("opus") => "audio/ogg",
        Some(extension) if extension.eq_ignore_ascii_case("m4a") => "audio/mp4",
        Some(extension) if extension.eq_ignore_ascii_case("mp4") => "audio/mp4",
        Some(extension) if extension.eq_ignore_ascii_case("aac") => "audio/aac",
        Some(extension) if extension.eq_ignore_ascii_case("flac") => "audio/flac",
        Some(extension) if extension.eq_ignore_ascii_case("webm") => "video/webm",
        Some(extension) if extension.eq_ignore_ascii_case("jpg") => "image/jpeg",
        Some(extension) if extension.eq_ignore_ascii_case("jpeg") => "image/jpeg",
        Some(extension) if extension.eq_ignore_ascii_case("png") => "image/png",
        Some(extension) if extension.eq_ignore_ascii_case("webp") => "image/webp",
        Some(extension) if extension.eq_ignore_ascii_case("gif") => "image/gif",
        Some(extension) if extension.eq_ignore_ascii_case("avif") => "image/avif",
        _ => "application/octet-stream",
    }
}

fn write_error(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    size: Option<u64>,
    allow_media: bool,
) {
    let mut extra = String::new();
    if let Some(size) = size {
        extra.push_str(&format!("Content-Range: bytes */{size}\r\n"));
    }
    if allow_media {
        extra.push_str("Allow: GET, HEAD\r\n");
    }
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nAccept-Ranges: bytes\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n"
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn write_headers(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    length: u64,
    content_range: Option<&str>,
) {
    let mut response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nAccept-Ranges: bytes\r\nContent-Length: {length}\r\nCache-Control: no-store\r\nConnection: close\r\n"
    );
    if let Some(content_range) = content_range {
        response.push_str(&format!("Content-Range: {content_range}\r\n"));
    }
    response.push_str("\r\n");
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn random_token() -> Result<String> {
    let mut bytes = [0_u8; 32];
    fill_entropy(&mut bytes)?;
    let alphabet = TOKEN_ALPHABET;
    let mut token = String::with_capacity(43);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        token.push(alphabet[usize::from(first >> 2)] as char);
        token.push(alphabet[usize::from(((first & 0x03) << 4) | (second >> 4))] as char);
        if chunk.len() > 1 {
            token.push(alphabet[usize::from(((second & 0x0f) << 2) | (third >> 6))] as char);
        }
        if chunk.len() > 2 {
            token.push(alphabet[usize::from(third & 0x3f)] as char);
        }
    }
    Ok(token)
}

#[cfg(unix)]
fn fill_entropy(bytes: &mut [u8]) -> Result<()> {
    File::open("/dev/urandom")
        .context("无法打开系统随机数源")?
        .read_exact(bytes)
        .context("无法读取系统随机数")
}

#[cfg(windows)]
fn fill_entropy(bytes: &mut [u8]) -> Result<()> {
    #[link(name = "bcrypt")]
    unsafe extern "C" {
        fn BCryptOpenAlgorithmProvider(
            algorithm: *mut *mut std::ffi::c_void,
            name: *const u16,
            implementation: *const u16,
            flags: u32,
        ) -> i32;
        fn BCryptGenRandom(
            algorithm: *mut std::ffi::c_void,
            buffer: *mut u8,
            length: u32,
            flags: u32,
        ) -> i32;
        fn BCryptCloseAlgorithmProvider(algorithm: *mut std::ffi::c_void, flags: u32) -> i32;
    }

    ensure!(bytes.len() <= u32::MAX as usize, "随机数缓冲区过大");
    const RNG_ALGORITHM: &[u16] = &[b'R' as u16, b'N' as u16, b'G' as u16, 0];
    let mut algorithm = std::ptr::null_mut();
    let status = unsafe {
        BCryptOpenAlgorithmProvider(&mut algorithm, RNG_ALGORITHM.as_ptr(), std::ptr::null(), 0)
    };
    ensure!(status >= 0, "无法打开系统随机数提供器: {status:#010x}");
    let status = unsafe { BCryptGenRandom(algorithm, bytes.as_mut_ptr(), bytes.len() as u32, 0) };
    unsafe {
        BCryptCloseAlgorithmProvider(algorithm, 0);
    }
    ensure!(status >= 0, "系统随机数生成失败: {status:#010x}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::ToSocketAddrs;
    use std::sync::atomic::AtomicU64;

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "moe-koo-media-test-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn root(&self) -> PathBuf {
            self.0.join("root")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setup() -> (TestDir, MediaServer, PathBuf) {
        let temp = TestDir::new();
        let root = temp.root();
        fs::create_dir(&root).unwrap();
        let audio = root.join("sample.mp3");
        fs::write(&audio, b"0123456789").unwrap();
        let server = MediaServer::start(&root).unwrap();
        (temp, server, audio)
    }

    fn authority(server: &MediaServer) -> String {
        server
            .url("")
            .strip_prefix("http://")
            .unwrap()
            .strip_suffix("/media/")
            .unwrap()
            .to_owned()
    }

    fn request(
        server: &MediaServer,
        method: &str,
        target: &str,
        headers: &str,
    ) -> (u16, String, String) {
        let mut stream = TcpStream::connect_timeout(
            &authority(server).to_socket_addrs().unwrap().next().unwrap(),
            Duration::from_secs(2),
        )
        .unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        stream
            .write_all(
                format!(
                    "{method} {target} HTTP/1.1\r\nHost: {}\r\n{headers}Connection: close\r\n\r\n",
                    authority(server)
                )
                .as_bytes(),
            )
            .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let text = String::from_utf8(response).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let status = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, head.to_owned(), body.to_owned())
    }

    #[test]
    fn multiple_roots_allow_each_tree_and_reject_outside_files() {
        let temp = TestDir::new();
        let first = temp.0.join("first");
        let second = temp.0.join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let first_file = first.join("first.mp3");
        let second_file = second.join("second.mp3");
        let outside = temp.0.join("outside.mp3");
        fs::write(&first_file, b"first").unwrap();
        fs::write(&second_file, b"second").unwrap();
        fs::write(&outside, b"outside").unwrap();

        let server = MediaServer::start_with_roots(&[first, second]).unwrap();
        assert!(server.register(&first_file).is_ok());
        assert!(server.register(&second_file).is_ok());
        assert!(server.register(&outside).is_err());
    }

    #[test]
    fn tokens_are_opaque_and_reused_per_path() {
        let (_temp, server, audio) = setup();
        let token = server.register(&audio).unwrap();
        assert_eq!(token.len(), 43);
        assert!(
            token
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        );
        assert!(!token.contains("sample"));

        // Re-registering the same file must not grow the registry.
        for _ in 0..64 {
            assert_eq!(server.register(&audio).unwrap(), token);
        }

        let other = audio.with_file_name("other.mp3");
        fs::write(&other, b"other").unwrap();
        assert_ne!(server.register(&other).unwrap(), token);

        assert_eq!(
            server.url(&token),
            format!("http://{}/media/{token}", authority(&server))
        );
    }

    #[test]
    fn ranges_cover_all_supported_forms() {
        assert_eq!(parse_range("bytes=0-4", 10).unwrap().start, 0);
        assert_eq!(parse_range("bytes=0-4", 10).unwrap().length, 5);
        assert_eq!(parse_range("bytes=2-", 10).unwrap().start, 2);
        assert_eq!(parse_range("bytes=2-", 10).unwrap().length, 8);
        assert_eq!(parse_range("bytes=-3", 10).unwrap().start, 7);
        assert_eq!(parse_range("bytes=-3", 10).unwrap().length, 3);
        assert_eq!(parse_range("bytes=-99", 10).unwrap().start, 0);
        assert_eq!(parse_range("bytes=-99", 10).unwrap().length, 10);
        assert_eq!(parse_range("bytes=0-99", 10).unwrap().length, 10);
        for invalid in [
            "",
            "items=0-1",
            "bytes=",
            "bytes=-",
            "bytes=-0",
            "bytes=5-4",
            "bytes=10-",
            "bytes=1-2,3-4",
            "bytes=18446744073709551616-",
        ] {
            assert!(parse_range(invalid, 10).is_err(), "{invalid}");
        }
        assert!(parse_range("bytes=0-", 0).is_err());
    }

    #[test]
    fn registration_rejects_escape_missing_files_and_directories() {
        let temp = TestDir::new();
        let root = temp.root();
        fs::create_dir(&root).unwrap();
        fs::create_dir(temp.0.join("outside")).unwrap();
        let outside = temp.0.join("outside/secret.mp3");
        fs::write(&outside, b"secret").unwrap();
        let server = MediaServer::start(&root).unwrap();

        assert!(server.register(&outside).is_err());
        assert!(
            server
                .register(&root.join("../outside/secret.mp3"))
                .is_err()
        );
        assert!(server.register(&root).is_err());
        assert!(server.register(&root.join("missing.mp3")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn registration_rejects_symlink_escape() {
        use std::os::unix::fs::symlink;

        let temp = TestDir::new();
        let root = temp.root();
        fs::create_dir(&root).unwrap();
        let outside = temp.0.join("secret.mp3");
        fs::write(&outside, b"secret").unwrap();
        symlink(&outside, root.join("link.mp3")).unwrap();
        let server = MediaServer::start(&root).unwrap();
        assert!(server.register(&root.join("link.mp3")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn registration_rejects_symlink_escape_when_supported() {
        use std::os::windows::fs::symlink_file;

        let temp = TestDir::new();
        let root = temp.root();
        fs::create_dir(&root).unwrap();
        let outside = temp.0.join("secret.mp3");
        fs::write(&outside, b"secret").unwrap();
        if symlink_file(&outside, root.join("link.mp3")).is_ok() {
            let server = MediaServer::start(&root).unwrap();
            assert!(server.register(&root.join("link.mp3")).is_err());
        }
    }

    #[test]
    fn http_get_head_and_ranges_work() {
        let (_temp, server, audio) = setup();
        let token = server.register(&audio).unwrap();
        let target = format!("/media/{token}");

        let (status, head, body) = request(&server, "GET", &target, "");
        assert_eq!(status, 200);
        assert!(head.contains("Content-Type: audio/mpeg\r\n"));
        assert!(head.contains("Accept-Ranges: bytes\r\n"));
        assert!(head.contains("Content-Length: 10\r\n"));
        assert_eq!(body, "0123456789");

        let (status, head, body) = request(&server, "HEAD", &target, "");
        assert_eq!(status, 200);
        assert!(head.contains("Content-Length: 10\r\n"));
        assert!(body.is_empty());

        for (range, expected_range, expected_body) in [
            ("bytes=2-5", "bytes 2-5/10", "2345"),
            ("bytes=5-", "bytes 5-9/10", "56789"),
            ("bytes=-3", "bytes 7-9/10", "789"),
        ] {
            let (status, head, body) =
                request(&server, "GET", &target, &format!("Range: {range}\r\n"));
            assert_eq!(status, 206);
            assert!(head.contains(&format!("Content-Range: {expected_range}")));
            assert!(head.contains(&format!("Content-Length: {}\r\n", expected_body.len())));
            assert_eq!(body, expected_body);
        }

        for range in ["bytes=10-", "bytes=invalid"] {
            let (status, head, body) =
                request(&server, "GET", &target, &format!("Range: {range}\r\n"));
            assert_eq!(status, 416);
            assert!(head.contains("Content-Range: bytes */10"));
            assert!(body.is_empty());
        }
    }

    #[test]
    fn http_rejects_wrong_routes_methods_and_hosts_without_leaking_tokens() {
        let (_temp, server, audio) = setup();
        let token = server.register(&audio).unwrap();
        let target = format!("/media/{token}");

        for wrong in [
            "/".to_owned(),
            format!("/media/{token}/extra"),
            format!("/media/{token}?download=1"),
            "/media/not-registered".to_owned(),
        ] {
            assert_eq!(request(&server, "GET", &wrong, "").0, 404);
        }
        assert_eq!(request(&server, "POST", &target, "").0, 405);

        let mut stream = TcpStream::connect(authority(&server)).unwrap();
        write!(
            stream,
            "GET /media/{token} HTTP/1.1\r\nHost: untrusted.example\r\n\r\n"
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 400"));
        assert!(!response.contains(&token));
    }

    #[test]
    fn malformed_and_oversized_requests_do_not_stop_the_server() {
        let (_temp, server, audio) = setup();
        let token = server.register(&audio).unwrap();
        let target = format!("/media/{token}");

        let mut stream = TcpStream::connect(authority(&server)).unwrap();
        stream.write_all(b"BROKEN\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 400"));

        let mut stream = TcpStream::connect(authority(&server)).unwrap();
        write!(
            stream,
            "GET {target} HTTP/1.1\r\nHost: {}\r\nX-Large: ",
            authority(&server)
        )
        .unwrap();
        let _ = stream.write_all(&vec![b'a'; MAX_HEADER_BYTES]);
        let mut response = String::new();
        let read = stream.read_to_string(&mut response);
        assert!(
            read.is_ok()
                || read
                    .as_ref()
                    .is_err_and(|error| error.kind() == io::ErrorKind::ConnectionReset)
        );
        assert!(response.starts_with("HTTP/1.1 431"));

        assert_eq!(request(&server, "GET", &target, "").0, 200);
    }

    #[test]
    fn drop_closes_the_loopback_listener() {
        let (_temp, server, _audio) = setup();
        let address = authority(&server);
        drop(server);
        assert!(
            TcpStream::connect_timeout(
                &address.to_socket_addrs().unwrap().next().unwrap(),
                Duration::from_secs(1)
            )
            .is_err()
        );
    }
}
