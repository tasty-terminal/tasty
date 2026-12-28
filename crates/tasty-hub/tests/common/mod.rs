//! 준비한 응답을 돌려주는 로컬 HTTP 서버.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use base64::Engine;
use sha2::{Digest, Sha256};
use tasty_hub::{Client, HubAddress};

pub struct Reply {
    pub status: &'static str,
    pub headers: String,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(value: &str) -> Self {
        Self {
            status: "200 OK",
            headers: String::new(),
            body: value.into(),
        }
    }

    pub fn file(bytes: impl AsRef<[u8]>, digest_of: impl AsRef<[u8]>) -> Self {
        let digest =
            base64::engine::general_purpose::STANDARD.encode(Sha256::digest(digest_of.as_ref()));
        Self {
            status: "200 OK",
            headers: format!("Repr-Digest: sha-256=:{digest}:\r\n"),
            body: bytes.as_ref().to_vec(),
        }
    }
}

/// 요청을 온 순서대로 `replies`로 답하고, 받은 요청 줄을 돌려준다.
pub fn serve(replies: Vec<Reply>) -> (Client, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        replies
            .into_iter()
            .map(|reply| {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut lines = BufReader::new(stream.try_clone().expect("clone")).lines();
                let request = lines.next().expect("request line").expect("read");
                while lines
                    .next()
                    .is_some_and(|line| !line.expect("read").is_empty())
                {}
                write!(
                    stream,
                    "HTTP/1.1 {}\r\nConnection: close\r\nContent-Length: {}\r\n{}\r\n",
                    reply.status,
                    reply.body.len(),
                    reply.headers
                )
                .expect("write head");
                stream.write_all(&reply.body).expect("write body");
                request
            })
            .collect()
    });
    let address = HubAddress::parse(&format!("http://127.0.0.1:{port}")).expect("valid");
    (Client::new(address, "0.0.0"), server)
}
