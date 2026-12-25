//! Talks to the server over real sockets.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;

use tempfile::TempDir;

use super::*;

const TRADES: &str = "trades/2024-01-000-16e858c9ede231bf.parquet";

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| {
            let (field, value) = line.split_once(':')?;
            field.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/fixtures/synthetic")
}

fn start(folder: &Path) -> SocketAddr {
    let site = Arc::new(Site::new(&Dataset::open(folder).unwrap()).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || listen(&listener, &site));
    address
}

fn exchange(address: SocketAddr, request: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(address).unwrap();
    let limit = Some(Duration::from_secs(20));
    stream.set_read_timeout(limit).unwrap();
    stream.write_all(request).unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    answer
}

fn send(address: SocketAddr, method: &str, path: &str, headers: &[&str]) -> Reply {
    let headers: String = headers.iter().map(|line| format!("{line}\r\n")).collect();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n{headers}\r\n"
    );
    let mut answer = exchange(address, request.as_bytes());
    let end = answer
        .windows(4)
        .position(|part| part == b"\r\n\r\n")
        .unwrap();
    let body = answer.split_off(end + 4);
    let head = String::from_utf8(answer).unwrap();
    Reply {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        head,
        body,
    }
}

#[test]
fn whole_files() {
    let address = start(&fixture());
    let file = fs::read(fixture().join(TRADES)).unwrap();
    let reply = send(address, "GET", &format!("/{TRADES}?v=1"), &[]);
    assert_eq!(reply.status, 200);
    assert!(reply.body == file);
    for (name, value) in [
        ("Content-Length", "563413"),
        ("Content-Type", "application/vnd.apache.parquet"),
        ("Cache-Control", "public, max-age=31536000, immutable"),
        ("Accept-Ranges", "bytes"),
        ("Access-Control-Allow-Origin", "*"),
        (
            "ETag",
            "\"16e858c9ede231bfcef7a47a58b0694df3d8e780ffc6e214a0ce31bf36b49217\"",
        ),
    ] {
        assert_eq!(reply.header(name), Some(value), "{name}");
    }
    let exposed = reply.header("Access-Control-Expose-Headers").unwrap();
    for name in ["Content-Range", "Content-Length", "ETag"] {
        assert!(exposed.contains(name), "{exposed}");
    }

    let reply = send(address, "GET", "/manifest.json", &[]);
    assert_eq!(reply.status, 200);
    assert!(reply.body == fs::read(fixture().join("manifest.json")).unwrap());
    assert_eq!(reply.header("Cache-Control"), Some("no-cache"));
    assert_eq!(reply.header("Content-Type"), Some("application/json"));
}

#[test]
fn byte_ranges() {
    let address = start(&fixture());
    let file = fs::read(fixture().join(TRADES)).unwrap();
    let path = format!("/{TRADES}");
    for (range, first, last) in [
        ("bytes=0-3", 0, 3),
        ("bytes=1000-99999", 1_000, 99_999),
        ("bytes=563412-", 563_412, 563_412),
        ("bytes=-1924", 561_489, 563_412),
        ("bytes=-9999999", 0, 563_412),
        ("bytes=563000-9999999", 563_000, 563_412),
    ] {
        let reply = send(address, "GET", &path, &[&format!("Range: {range}")]);
        assert_eq!(reply.status, 206, "{range}");
        assert!(reply.body == file[first..=last], "{range}");
        let expected = format!("bytes {first}-{last}/563413");
        assert_eq!(reply.header("Content-Range"), Some(expected.as_str()));
        let length = (last - first + 1).to_string();
        assert_eq!(reply.header("Content-Length"), Some(length.as_str()));
    }
    for range in ["bytes=563413-", "bytes=-0"] {
        let reply = send(address, "GET", &path, &[&format!("Range: {range}")]);
        assert_eq!(reply.status, 416, "{range}");
        assert_eq!(reply.header("Content-Range"), Some("bytes */563413"));
        assert_eq!(reply.header("Access-Control-Allow-Origin"), Some("*"));
    }
    for range in ["bytes=0-1,5-6", "bytes=9-1", "nonsense"] {
        let reply = send(address, "GET", &path, &[&format!("Range: {range}")]);
        assert_eq!(
            (reply.status, reply.body.len()),
            (200, file.len()),
            "{range}"
        );
        assert_eq!(reply.header("Content-Range"), None);
    }
    let reply = send(address, "GET", "/manifest.json", &["Range: bytes=2-10"]);
    assert_eq!((reply.status, &reply.body[..]), (206, &b"  \"format"[..]));
}

#[test]
fn head_and_options() {
    let address = start(&fixture());
    let reply = send(
        address,
        "HEAD",
        &format!("/{TRADES}"),
        &["Range: bytes=0-3"],
    );
    assert_eq!((reply.status, reply.body.len()), (200, 0));
    assert_eq!(reply.header("Content-Length"), Some("563413"));

    let reply = send(
        address,
        "OPTIONS",
        &format!("/{TRADES}"),
        &["Origin: http://localhost"],
    );
    assert_eq!((reply.status, reply.body.len()), (200, 0));
    let allowed = reply.header("Access-Control-Allow-Headers").unwrap();
    assert!(allowed.contains("Range"), "{allowed}");
    assert_eq!(reply.header("Access-Control-Allow-Methods"), Some(METHODS));

    let reply = send(address, "DELETE", &format!("/{TRADES}"), &[]);
    assert_eq!((reply.status, reply.header("Allow")), (405, Some(METHODS)));
    assert!(fixture().join(TRADES).exists());
}

const METHODS: &str = "GET, HEAD, OPTIONS";

#[test]
fn caching() {
    let address = start(&fixture());
    let path = format!("/{TRADES}");
    let etag = send(address, "HEAD", &path, &[]);
    let etag = etag.header("ETag").unwrap();
    for tags in [etag, &format!("\"x\", W/{etag}"), "*"] {
        let reply = send(address, "GET", &path, &[&format!("If-None-Match: {tags}")]);
        assert_eq!((reply.status, reply.body.len()), (304, 0), "{tags}");
        assert_eq!(reply.header("ETag"), Some(etag));
    }
    let reply = send(
        address,
        "GET",
        &path,
        &["If-None-Match: \"x\"", "Range: bytes=0-3"],
    );
    assert_eq!((reply.status, &reply.body[..]), (206, &b"PAR1"[..]));

    let current = format!("If-Range: {etag}");
    let reply = send(address, "GET", &path, &[&current, "Range: bytes=0-3"]);
    assert_eq!((reply.status, reply.body.len()), (206, 4));
    let reply = send(
        address,
        "GET",
        &path,
        &["If-Range: \"old\"", "Range: bytes=0-3"],
    );
    assert_eq!((reply.status, reply.body.len()), (200, 563_413));
}

#[test]
fn several_requests_on_one_connection() {
    let address = start(&fixture());
    let request = format!(
        "GET /{TRADES} HTTP/1.1\r\nIf-None-Match: *\r\n\r\n\
         HEAD /{TRADES} HTTP/1.1\r\n\r\n\
         GET /{TRADES} HTTP/1.1\r\nRange: bytes=0-3\r\n\r\n\
         GET /nothing HTTP/1.1\r\nConnection: close\r\n\r\n"
    );
    let answer = String::from_utf8(exchange(address, request.as_bytes())).unwrap();
    let statuses: Vec<&str> = answer
        .match_indices("HTTP/1.1 ")
        .map(|(at, _)| &answer[at + 9..at + 12])
        .collect();
    assert_eq!(statuses, ["304", "200", "206", "404"]);
    assert!(answer.contains("\r\n\r\nPAR1HTTP/1.1 404 "));
}

#[test]
fn only_listed_files_are_served() {
    let folder = copy();
    fs::write(folder.path().join("secret.txt"), "secret").unwrap();
    fs::write(folder.path().join("trades/other.parquet"), "secret").unwrap();
    let address = start(folder.path());
    for path in [
        "/",
        "/secret.txt",
        "/trades",
        "/trades/",
        "/trades/other.parquet",
        "/trades/../secret.txt",
        "/trades/%2e%2e/secret.txt",
        "/..%5csecret.txt",
        "/../Cargo.toml",
        "//manifest.json",
        "manifest.json",
        "/C:/Windows/win.ini",
    ] {
        let reply = send(address, "GET", path, &[]);
        assert_eq!(reply.status, 404, "{path}");
        assert!(!reply.body.windows(6).any(|part| part == b"secret"));
    }
}

#[test]
fn bad_requests_do_not_stop_the_server() {
    let folder = copy();
    fs::write(folder.path().join(TRADES), "short").unwrap();
    let address = start(folder.path());
    let reply = send(address, "GET", &format!("/{TRADES}"), &[]);
    assert_eq!(reply.status, 500);
    let message = String::from_utf8(reply.body).unwrap();
    assert!(
        message.contains("is 5 bytes but the manifest says 563413"),
        "{message}"
    );

    for request in [
        &b"\r\n\r\n"[..],
        b"GET\r\n\r\n",
        b"\xff\xfe\x00 / HTTP/1.1\r\n\r\n",
        b"GET / HTTP/9.9\r\nConnection: close\r\n\r\n",
        b"GET / HTTP/1.1\r\nno colon\r\n\r\n",
    ] {
        let reply = String::from_utf8(exchange(address, request)).unwrap();
        assert!(reply.starts_with("HTTP/1.1 400 "), "{reply}");
    }
    // A length that no memory could hold.
    let length = format!("Content-Length: {}", u64::MAX);
    assert_eq!(send(address, "POST", "/", &[&length]).status, 405);
    // Connections that stay open without finishing a request.
    let idle: Vec<TcpStream> = (0..20)
        .map(|_| {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .write_all(b"GET /manifest.json HTTP/1.1\r\n")
                .unwrap();
            stream
        })
        .collect();
    let requests: Vec<_> = (0..8)
        .map(|_| thread::spawn(move || send(address, "GET", "/manifest.json", &[]).status))
        .collect();
    for request in requests {
        assert_eq!(request.join().unwrap(), 200);
    }
    drop(idle);
}

#[test]
fn checksums_must_be_fit_for_a_header() {
    let folder = copy();
    let path = folder.path().join("manifest.json");
    let manifest = fs::read_to_string(&path).unwrap();
    let digest = "16e858c9ede231bfcef7a47a58b0694df3d8e780ffc6e214a0ce31bf36b49217";
    fs::write(&path, manifest.replace(digest, "x\\r\\nSet-Cookie: a=b")).unwrap();
    assert!(Dataset::open(folder.path()).is_err());
}

/// Copies the manifest and one data file, which is all these tests ask for.
fn copy() -> TempDir {
    let folder = TempDir::new().unwrap();
    fs::create_dir(folder.path().join("trades")).unwrap();
    for file in ["manifest.json", TRADES] {
        fs::copy(fixture().join(file), folder.path().join(file)).unwrap();
    }
    folder
}
