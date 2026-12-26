//! One HTTP exchange between two owned endpoints. Close the ephemeral
//! listener before receiving any data and never dispatch a third party's BRP.
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::Duration,
};

pub(super) struct Pair {
    client: TcpStream,
    server: TcpStream,
}

impl Pair {
    pub(super) fn connect() -> io::Result<Self> {
        let timeout = Duration::from_secs(1);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let client = TcpStream::connect_timeout(&listener.local_addr()?, timeout)?;
        listener.set_nonblocking(true)?;
        let (server, peer) = listener.accept()?;
        drop(listener);
        if peer != client.local_addr()? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        for stream in [&client, &server] {
            stream.set_read_timeout(Some(timeout))?;
            stream.set_write_timeout(Some(timeout))?;
        }
        Ok(Self { client, server })
    }

    pub(super) fn post(&self, json: &[u8]) -> io::Result<Vec<u8>> {
        let host = self.server.local_addr()?;
        transfer(&self.client, &self.server, &format!("POST / HTTP/1.1\r\nHost: {host}"), json)
    }

    pub(super) fn reply(&self, json: &[u8]) -> io::Result<Vec<u8>> {
        transfer(&self.server, &self.client, "HTTP/1.1 200 OK", json)
    }
}

// Only the small, fixed lab requests and replies use this synchronous pair.
fn transfer(mut sender: &TcpStream, receiver: &TcpStream, start: &str, body: &[u8]) -> io::Result<Vec<u8>> {
    const LIMIT: usize = 8192;
    if body.len() > LIMIT {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let header = format!(
        "{start}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    sender.write_all(header.as_bytes())?;
    sender.write_all(body)?;
    let mut reader = BufReader::new(receiver);
    let mut length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length: ") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let length = length.filter(|n| *n <= LIMIT).ok_or(io::ErrorKind::InvalidData)?;
    let mut received = vec![0; length];
    reader.read_exact(&mut received)?;
    Ok(received)
}

#[test]
fn no_listener_survives_the_handshake() {
    let pair = Pair::connect().unwrap();
    assert!(TcpStream::connect(pair.server.local_addr().unwrap()).is_err());
    assert_eq!(pair.post(br#"{"id":1}"#).unwrap(), br#"{"id":1}"#);
    assert_eq!(pair.reply(br#"{"result":true}"#).unwrap(), br#"{"result":true}"#);
    assert!(pair.post(&[0; 8193]).is_err());
}
