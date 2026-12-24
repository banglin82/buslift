//! A minimal in-process NATS server: enough of the protocol to accept one
//! client and capture what it publishes.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

const INFO: &str = "INFO {\"server_id\":\"test\",\"version\":\"2.10.0\",\"proto\":1,\
                    \"max_payload\":1048576,\"headers\":true}\r\n";

/// One message received from the client.
#[derive(Debug)]
pub struct Published {
    pub subject: String,
    pub headers: Vec<(String, String)>,
    pub payload: Vec<u8>,
}

impl Published {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

pub struct MockNats {
    pub url: String,
    received: mpsc::Receiver<Published>,
}

impl MockNats {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("nats://{}", listener.local_addr().unwrap());
        let (tx, received) = mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            // Ends when the client disconnects.
            let _ = serve(stream, &tx);
        });
        Self { url, received }
    }

    /// The next published message, waiting a few seconds for it.
    pub fn next(&self) -> Published {
        self.received
            .recv_timeout(Duration::from_secs(5))
            .expect("a published message")
    }

    /// Whether nothing else has arrived.
    pub fn is_idle(&self) -> bool {
        self.received
            .recv_timeout(Duration::from_millis(100))
            .is_err()
    }
}

fn serve(mut stream: TcpStream, tx: &mpsc::Sender<Published>) -> std::io::Result<()> {
    stream.write_all(INFO.as_bytes())?;
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.as_slice() {
            ["PING"] => stream.write_all(b"PONG\r\n")?,
            // HPUB <subject> [reply] <header bytes> <total bytes>
            ["HPUB", subject, .., header_len, total_len] => {
                let header_len: usize = header_len.parse().unwrap();
                let total_len: usize = total_len.parse().unwrap();
                let mut body = vec![0; total_len + 2];
                reader.read_exact(&mut body)?;
                let headers = String::from_utf8_lossy(&body[..header_len])
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
                    .collect();
                let _ = tx.send(Published {
                    subject: (*subject).to_string(),
                    headers,
                    payload: body[header_len..total_len].to_vec(),
                });
            }
            _ => {}
        }
    }
}
