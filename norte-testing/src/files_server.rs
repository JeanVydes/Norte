//! A tiny scripted `HTTP` server for the adapter tests.
//!
//! The client speaks real `HTTP` to it over a socket, so nothing about the wire
//! is mocked: only the answers are scripted. Each request is recorded so a test
//! can check the method, the path and the headers the adapter actually sent.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// One request the server received.
#[derive(Clone, Debug, Default)]
pub struct Recorded {
    /// The request line, `METHOD PATH VERSION`.
    pub line: String,
    /// Every header, lowercase, in order.
    pub headers: Vec<(String, String)>,
    /// The body, as raw bytes.
    pub body: Vec<u8>,
}

impl Recorded {
    /// The method of the request line.
    #[must_use]
    pub fn method(&self) -> &str {
        self.line.split_whitespace().next().unwrap_or_default()
    }

    /// The path of the request line, query included.
    #[must_use]
    pub fn path(&self) -> &str {
        self.line.split_whitespace().nth(1).unwrap_or_default()
    }

    /// The first value of `name`, whatever its case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The body as text, for a multipart or JSON assertion.
    #[must_use]
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// One scripted answer.
pub struct Answer {
    /// The status line text, such as `200 OK`.
    pub status: &'static str,
    /// Extra headers besides `Content-Length`.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
    /// Where to pause while writing the body, so a client sees two chunks.
    ///
    /// A body written in one call usually arrives in one chunk, which would
    /// hide a decoder that mishandles a split. Writing half, flushing, waiting
    /// and writing the rest reproduces what a slow network does.
    pub split_at: Option<usize>,
}

impl Answer {
    /// A `200` answer with a JSON body.
    #[must_use]
    pub fn json(body: &str) -> Self {
        Self {
            status: "200 OK",
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: body.as_bytes().to_vec(),
            split_at: None,
        }
    }

    /// A `200` answer with raw bytes.
    #[must_use]
    pub fn bytes(body: &[u8]) -> Self {
        Self {
            status: "200 OK",
            headers: vec![(
                "content-type".to_owned(),
                "application/octet-stream".to_owned(),
            )],
            body: body.to_vec(),
            split_at: None,
        }
    }

    /// An answer with `status` and no body.
    #[must_use]
    pub fn status(status: &'static str) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            split_at: None,
        }
    }

    /// The same answer, with `name: value` added.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// The same answer, written in two chunks split at `offset` bytes.
    #[must_use]
    pub fn split_at(mut self, offset: usize) -> Self {
        self.split_at = Some(offset);
        self
    }
}

/// The answers left to give, shared by the connection threads.
type Script = Arc<Mutex<std::vec::IntoIter<Answer>>>;

/// A server answering each request with the next scripted answer.
pub struct Server {
    /// The base URL, `http://127.0.0.1:port`.
    pub base: String,
    /// What it received, in order.
    pub recorded: Arc<Mutex<Vec<Recorded>>>,
    script: Script,
}

impl Server {
    /// Starts a server that answers with `answers`, in order, and then `404`.
    ///
    /// It runs on its own thread until the process ends; the tests are short
    /// and the listener is closed with the process.
    ///
    /// # Panics
    ///
    /// Panics when the loopback socket cannot be bound, which no test
    /// environment can recover from anyway.
    #[must_use]
    pub fn start(answers: Vec<Answer>) -> Self {
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
            panic!("a loopback socket is available in a test environment");
        };
        let Ok(address) = listener.local_addr() else {
            panic!("a bound listener has a local address");
        };
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&recorded);
        let script: Script = Arc::new(Mutex::new(answers.into_iter()));
        let shared = Arc::clone(&script);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let seen = Arc::clone(&seen);
                let script = Arc::clone(&shared);
                std::thread::spawn(move || serve(stream, &seen, &script));
            }
        });
        Self {
            base: format!("http://{address}"),
            recorded,
            script,
        }
    }

    /// Rewrites the first scripted answer before it is given.
    ///
    /// A test needs it when an answer must name the server's own address, which
    /// is only known once it is listening.
    pub fn rewrite_first(&self, rewrite: impl FnOnce(&mut Answer)) {
        let Ok(mut script) = self.script.lock() else {
            return;
        };
        // The script is a consuming iterator, so a peek is done by taking the
        // first answer out, rewriting it and putting it back in front.
        let rest: Vec<Answer> = script.by_ref().collect();
        let mut answers = rest.into_iter();
        let Some(mut first) = answers.next() else {
            return;
        };
        rewrite(&mut first);
        *script = std::iter::once(first)
            .chain(answers)
            .collect::<Vec<_>>()
            .into_iter();
    }

    /// What it received so far.
    #[must_use]
    pub fn recorded(&self) -> Vec<Recorded> {
        self.recorded.lock().map(|r| r.clone()).unwrap_or_default()
    }

    /// The one request it received, failing the test when there is not exactly
    /// one.
    ///
    /// # Panics
    ///
    /// Panics when the server did not receive exactly one request: the
    /// assertion is the point of the helper.
    #[must_use]
    pub fn one(&self) -> Recorded {
        let recorded = self.recorded();
        assert_eq!(recorded.len(), 1, "expected one request, got {recorded:?}");
        match recorded.into_iter().next() {
            Some(request) => request,
            None => panic!("a vector of length one has one element"),
        }
    }
}

/// Serves one request of a connection and closes it, as the answers'
/// `Connection: close` says it will.
fn serve(stream: TcpStream, seen: &Mutex<Vec<Recorded>>, script: &Script) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut headers = Vec::new();
        let mut length = 0usize;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                break;
            }
            let header = header.trim_end().to_owned();
            if let Some((name, value)) = header.split_once(':') {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim().to_owned();
                if name == "content-length" {
                    length = value.parse().unwrap_or(0);
                }
                headers.push((name, value));
            }
        }
        let mut body = vec![0u8; length];
        let _ = reader.read_exact(&mut body);
        if let Ok(mut seen) = seen.lock() {
            seen.push(Recorded {
                line: line.trim_end().to_owned(),
                headers,
                body,
            });
        }
        let answer = script
            .lock()
            .ok()
            .and_then(|mut script| script.next())
            .unwrap_or(Answer::status("404 Not Found"));
        let mut head = format!("HTTP/1.1 {}\r\n", answer.status);
        for (name, value) in &answer.headers {
            let _ = write!(head, "{name}: {value}\r\n");
        }
        let _ = write!(
            head,
            "Content-Length: {}\r\nConnection: close\r\n\r\n",
            answer.body.len()
        );
        let _ = writer.write_all(head.as_bytes());
        match answer.split_at {
            Some(offset) if offset < answer.body.len() => {
                let (first, rest) = answer.body.split_at(offset);
                let _ = writer.write_all(first);
                let _ = writer.flush();
                std::thread::sleep(std::time::Duration::from_millis(50));
                let _ = writer.write_all(rest);
            }
            _ => {
                let _ = writer.write_all(&answer.body);
            }
        }
        let _ = writer.flush();
        // The answer says `Connection: close`, so the connection ends here.
    }
}
