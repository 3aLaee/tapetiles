//! The small part of HTTP/1.1 that serving files takes.

use std::io::{self, BufRead, Cursor, ErrorKind, Read, Write};

/// Longest request line and headers together.
const MAX_HEAD: u64 = 64 * 1024;

pub type Body = Box<dyn Read>;

pub struct Request {
    pub method: String,
    /// The path and query, as sent.
    pub target: String,
    headers: Vec<(String, String)>,
    is_last: bool,
}

impl Request {
    /// Reads the next request of a connection, or `None` if the client has closed it.
    ///
    /// The error kind is `InvalidData` if this is not a request.
    pub fn read(input: &mut impl BufRead) -> io::Result<Option<Self>> {
        let mut head = input.take(MAX_HEAD);
        let mut line = String::new();
        if head.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let mut words = line.trim_end().split(' ');
        let (Some(method), Some(target), Some(version), None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return Err(ErrorKind::InvalidData.into());
        };
        let mut request = Self {
            method: method.into(),
            target: target.into(),
            headers: Vec::new(),
            is_last: match version {
                "HTTP/1.1" => false,
                "HTTP/1.0" => true,
                _ => return Err(ErrorKind::InvalidData.into()),
            },
        };
        loop {
            line.clear();
            head.read_line(&mut line)?;
            if matches!(line.as_str(), "\r\n" | "\n") {
                break;
            }
            // Also ends here if the head is cut short or too long.
            let (name, value) = line.split_once(':').ok_or(ErrorKind::InvalidData)?;
            request.headers.push((name.into(), value.trim().into()));
        }
        let closes = |value: &str| value.eq_ignore_ascii_case("close");
        // Nothing here takes a body. What follows one that was not read is not a request.
        request.is_last |= request.header("Connection").is_some_and(closes)
            || request.header("Content-Length").is_some()
            || request.header("Transfer-Encoding").is_some();
        Ok(Some(request))
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(found, _)| found.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Whether the connection closes after the reply.
    pub fn is_last(&self) -> bool {
        self.is_last
    }
}

pub struct Reply {
    /// Code and reason, such as `200 OK`.
    status: &'static str,
    headers: Vec<(&'static str, String)>,
    /// What to send after the headers. HEAD requests and status 304 leave it out.
    pub body: Option<Body>,
    length: u64,
}

impl Reply {
    pub fn new(status: &'static str, body: Option<Body>, length: u64) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body,
            length,
        }
    }

    pub fn text(status: &'static str, message: impl Into<String>) -> Self {
        let message = message.into();
        let length = message.len() as u64;
        Self::new(status, Some(Box::new(Cursor::new(message))), length)
            .with("Content-Type", "text/plain; charset=utf-8")
    }

    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    pub fn send(self, output: &mut impl Write) -> io::Result<()> {
        write!(output, "HTTP/1.1 {}\r\n", self.status)?;
        for (name, value) in &self.headers {
            write!(output, "{name}: {value}\r\n")?;
        }
        write!(output, "Content-Length: {}\r\n\r\n", self.length)?;
        if let Some(mut body) = self.body
            && io::copy(&mut body, output)? != self.length
        {
            return Err(io::Error::other("a file got shorter while it was sent"));
        }
        output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &[u8]) -> io::Result<Option<Request>> {
        Request::read(&mut &text[..])
    }

    #[test]
    fn requests_on_one_connection() {
        let mut input =
            &b"GET /a?b HTTP/1.1\r\nrange:  bytes=0-1 \r\n\r\nHEAD /c HTTP/1.0\r\n\r\n"[..];
        let first = Request::read(&mut input).unwrap().unwrap();
        assert_eq!((&*first.method, &*first.target), ("GET", "/a?b"));
        assert_eq!(first.header("Range"), Some("bytes=0-1"));
        assert!(!first.is_last());
        let second = Request::read(&mut input).unwrap().unwrap();
        assert_eq!((&*second.method, &*second.target), ("HEAD", "/c"));
        assert!(second.is_last());
        assert!(Request::read(&mut input).unwrap().is_none());
    }

    #[test]
    fn a_connection_ends_after_a_body() {
        for header in [
            "Connection: Close",
            "Content-Length: 18446744073709551615",
            "Transfer-Encoding: chunked",
        ] {
            let request = read(format!("GET / HTTP/1.1\r\n{header}\r\n\r\n").as_bytes());
            assert!(request.unwrap().unwrap().is_last(), "{header}");
        }
    }

    #[test]
    fn other_input_is_refused() {
        let endless = [b"GET / HTTP/1.1\r\nx: ".as_slice(), &[b'a'; 100_000]].concat();
        for bytes in [
            &b"\r\n\r\n"[..],
            b"GET\r\n\r\n",
            b"GET / HTTP/9.9\r\n\r\n",
            b"GET /a b HTTP/1.1\r\n\r\n",
            b"\xff\xfe\x00 / HTTP/1.1\r\n\r\n",
            b"GET / HTTP/1.1\r\nno colon\r\n\r\n",
            b"GET / HTTP/1.1\r\nHost: a\r\n",
            &endless,
        ] {
            let error = read(bytes).err().expect("this is not a request");
            assert_eq!(error.kind(), ErrorKind::InvalidData);
        }
    }

    #[test]
    fn a_short_body_is_an_error() {
        let reply = Reply::new("200 OK", Some(Box::new(&b"abc"[..])), 4);
        assert!(reply.send(&mut Vec::new()).is_err());
    }
}
