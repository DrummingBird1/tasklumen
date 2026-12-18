use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const TIME: Duration = Duration::from_secs(20);

/// A web server on this PC, for one test.
pub(in crate::win) struct TestServer {
    /// Without a slash at the end.
    pub(in crate::win) address: String,
    requests: Arc<Mutex<Vec<Vec<String>>>>,
    stop: Arc<AtomicBool>,
    port: u16,
}

impl TestServer {
    /// `answer` gets the path of each request and writes whatever it wants. Then the connection
    /// is closed.
    pub(in crate::win) fn new(
        answer: impl Fn(&str, &mut TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Self {
            address: format!("http://127.0.0.1:{port}"),
            requests: Arc::default(),
            stop: Arc::default(),
            port,
        };
        let (requests, stop) = (server.requests.clone(), server.stop.clone());
        let answer = Arc::new(answer);
        thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let (requests, answer) = (requests.clone(), answer.clone());
                thread::spawn(move || {
                    let mut stream = stream.unwrap();
                    let lines = BufReader::new(stream.try_clone().unwrap()).lines();
                    let lines = lines.map_while(|line| line.ok().filter(|line| !line.is_empty()));
                    let lines: Vec<String> = lines.collect();
                    let first = lines.first().cloned().unwrap_or_default();
                    requests.lock().unwrap().push(lines);
                    answer(first.split(' ').nth(1).unwrap_or_default(), &mut stream);
                });
            }
        });
        server
    }

    /// The paths that somebody has asked for.
    pub(in crate::win) fn paths(&self) -> Vec<String> {
        let requests = self.requests.lock().unwrap();
        let paths = requests
            .iter()
            .map(|lines| lines[0].split(' ').nth(1).unwrap().to_owned());
        paths.collect()
    }

    fn get(&self, path: &str, limit: usize) -> result::Result<Vec<u8>, FetchError> {
        let url = format!("{}/{path}", self.address);
        super::get(&url, limit, TIME, &mut |_| true)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// Writes an answer. The other side may have gone already.
pub(in crate::win) fn reply(stream: &mut TcpStream, head: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {head}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn windows_error(result: result::Result<Vec<u8>, FetchError>) -> u32 {
    match result.unwrap_err() {
        FetchError::Windows(error) => error.code,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_arrives_as_it_is() {
    let file: Vec<u8> = (0..1_000_000_u32).map(|number| number as u8).collect();
    let expected = file.clone();
    let server = TestServer::new(move |_, stream| reply(stream, "200 OK", &file));
    let mut steps = Vec::new();
    let url = format!("{}/a/b.bin", server.address);
    let received = get(&url, expected.len(), TIME, &mut |bytes| {
        steps.push(bytes);
        true
    });
    assert!(received.unwrap() == expected);
    assert!(steps.is_sorted() && steps.len() > 1);
    assert_eq!(server.paths(), ["/a/b.bin"]);
}

#[test]
fn a_request_does_not_say_who_asks() {
    let server = TestServer::new(|path, stream| match path {
        "/first" => reply(
            stream,
            "302 Found\r\nLocation: /second\r\nSet-Cookie: id=1234; Path=/",
            b"",
        ),
        _ => reply(stream, "200 OK", b"file"),
    });
    assert_eq!(server.get("first", 10), Ok(b"file".to_vec()));
    assert_eq!(server.get("third", 10), Ok(b"file".to_vec()));
    assert_eq!(server.paths(), ["/first", "/second", "/third"]);
    for lines in server.requests.lock().unwrap().iter() {
        let (first, lines) = lines.split_first().unwrap();
        assert!(
            first.starts_with("GET /") && first.ends_with(" HTTP/1.1"),
            "{first}"
        );
        for line in lines {
            let known = [
                "Connection: Keep-Alive",
                "Pragma: no-cache",
                "Cache-Control: no-cache",
                "User-Agent: Tasklumen",
            ];
            let host = format!("Host: 127.0.0.1:{}", server.port);
            assert!(known.contains(&&line[..]) || *line == host, "{line}");
        }
    }
}

/// In the networks of companies Windows often signs in by itself.
#[test]
fn a_server_that_asks_for_a_password_gets_none() {
    for (status, line) in [
        (401, "401 Unauthorized\r\nWWW-Authenticate: NTLM"),
        (401, "401 Unauthorized\r\nWWW-Authenticate: Negotiate"),
        (
            407,
            "407 Proxy Authentication Required\r\nProxy-Authenticate: NTLM",
        ),
    ] {
        let server = TestServer::new(move |_, stream| reply(stream, line, b""));
        assert_eq!(server.get("a", 10), Err(FetchError::Server(status)));
        let requests = server.requests.lock().unwrap();
        let mut lines = requests.iter().flatten();
        assert!(lines.all(|line| !line.contains("uthorization")), "{line}");
    }
}

#[test]
fn only_the_file_itself_counts_as_an_answer() {
    let server = TestServer::new(|path, stream| {
        reply(stream, &path[1..].replace('-', " "), b"not the file");
    });
    for (answer, status) in [
        ("404-Not-Found", 404),
        ("500-Error", 500),
        ("204-No-Content", 204),
        ("206-Partial-Content", 206),
    ] {
        let expected = Err(FetchError::Server(status));
        assert_eq!(server.get(answer, 100), expected, "{answer}");
    }
    // It does not say where the file is.
    assert!(server.get("302-Found", 100).is_err());
}

#[test]
fn a_circle_of_servers_comes_to_an_end() {
    let server = TestServer::new(|_, stream| {
        reply(stream, "302 Found\r\nLocation: /again", b"");
    });
    assert!(server.get("again", 10).is_err());
    assert_eq!(server.paths().len(), MAX_REDIRECTS as usize + 1);
}

#[test]
fn a_file_over_the_limit_is_refused() {
    let server = TestServer::new(|path, stream| match path {
        // Ten bytes, without saying so before.
        "/parts" => {
            let text = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
                        5\r\n01234\r\n5\r\n56789\r\n0\r\n\r\n";
            stream.write_all(text.as_bytes()).unwrap();
        }
        // It only says that much. Nobody waits for it.
        "/claim" => {
            let text = "HTTP/1.1 200 OK\r\nContent-Length: 4000000000\r\n\r\n";
            stream.write_all(text.as_bytes()).unwrap();
            thread::sleep(TIME);
        }
        "/nonsense" => {
            let text = "HTTP/1.1 200 OK\r\nContent-Length: 99999999999999\r\n\r\n";
            stream.write_all(text.as_bytes()).unwrap();
        }
        _ => reply(stream, "200 OK", b"0123456789"),
    });
    for path in ["whole", "parts"] {
        let file = server.get(path, 10);
        assert_eq!(file, Ok(b"0123456789".to_vec()), "{path}");
        let refused = server.get(path, 9);
        assert_eq!(refused, Err(UpdateError::TooLarge.into()), "{path}");
    }
    let started = Instant::now();
    let refused = server.get("claim", 1_000_000);
    assert_eq!(refused, Err(UpdateError::TooLarge.into()));
    assert!(started.elapsed() < TIME / 2);
    assert!(server.get("nonsense", 1_000_000).is_err());
}

#[test]
fn half_a_file_is_no_file() {
    let server = TestServer::new(|path, stream| {
        let head = match path {
            "/length" => "Content-Length: 10\r\n\r\n01234",
            _ => "Transfer-Encoding: chunked\r\n\r\n5\r\n01234\r\n5\r\n567",
        };
        let text = format!("HTTP/1.1 200 OK\r\n{head}");
        stream.write_all(text.as_bytes()).unwrap();
    });
    assert!(server.get("length", 100).is_err());
    assert!(server.get("parts", 100).is_err());
}

#[test]
fn a_silent_server_does_not_keep_us() {
    let server = TestServer::new(|path, stream| {
        if path == "/half" {
            let text = "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n01234";
            stream.write_all(text.as_bytes()).unwrap();
        }
        thread::sleep(TIME);
    });
    for path in ["nothing", "half"] {
        let url = format!("{}/{path}", server.address);
        let started = Instant::now();
        let result = get(&url, 100, Duration::from_secs(1), &mut |_| true);
        assert_eq!(windows_error(result), ERROR_WINHTTP_TIMEOUT, "{path}");
        let mut calls = 0;
        let result = get(&url, 100, TIME, &mut |_| {
            calls += 1;
            calls < 5
        });
        assert_eq!(result, Err(FetchError::Cancelled), "{path}");
        assert!(started.elapsed() < TIME / 2, "{path}");
    }
}

#[test]
fn only_a_secure_address_is_used() {
    for wrong in [
        "",
        "example.org/a",
        "ftp://example.org/a",
        "https://example.org",
        "https://example.org:x/a",
        "https://example.org:99999/a",
        "file:///C:/a",
    ] {
        let result = get(wrong, 10, TIME, &mut |_| true);
        assert_eq!(windows_error(result), ERROR_WINHTTP_INVALID_URL, "{wrong}");
    }
    let url = Url::parse("https://example.org/a/b").unwrap();
    assert!(url.secure && url.port == 443);
    assert_eq!(url.path, Wide::new("/a/b").unwrap());
}
