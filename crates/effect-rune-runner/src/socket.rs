//! `RuneSocket` (docs/DESIGN.md section 6.2): reads a daemon's socket as a host stream. The
//! stream `effect-rune/socket.lines` connects to a Unix socket or a TCP address, optionally
//! writes a request (a subscription, say), then sends every line it reads until the other side
//! closes it. Built for line-delimited protocols (NDJSON event feeds): the script gets events as
//! they come, with no polling and no long-poll call held open.
//!
//! Closing the script's Stream shuts the socket down, which ends a read blocked on it at once.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::Duration;

use effect_rune_js::{HostFunctions, StreamSink};
use serde::{Deserialize, Serialize};

/// Where to connect: `{ unix: path }` or `{ tcp: "host:port" }`.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged)]
pub enum Address {
    Unix { unix: String },
    Tcp { tcp: String },
}

/// `RuneSocket.lines`' arguments.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LinesArg {
    pub address: Address,
    /// Written once connected, as is (end it with `\n` for a line protocol).
    #[serde(default)]
    pub send: Option<String>,
    /// A longer line fails the stream (`lineTooLong`). Default 1 MiB.
    #[serde(default)]
    pub max_line_bytes: Option<usize>,
    /// How long connecting may take. Default 5 s (TCP; a Unix connect does not wait).
    #[serde(default)]
    pub connect_timeout_ms: Option<u64>,
}

/// Why the stream failed, as `RuneSocket`'s `SocketError` decodes it.
#[derive(Serialize, Debug, PartialEq)]
#[serde(tag = "_tag", rename = "SocketError")]
pub struct SocketError {
    pub reason: Reason,
    pub message: String,
}

#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// The address did not parse, or Unix sockets are not available here.
    BadAddress,
    Connect,
    Write,
    Read,
    LineTooLong,
}

fn error(reason: Reason, message: impl Into<String>) -> SocketError {
    SocketError {
        reason,
        message: message.into(),
    }
}

/// A connected socket: what to read, what to write, and how to shut it down from another thread.
struct Conn {
    read: Box<dyn Read + Send>,
    write: Box<dyn Write + Send>,
    shutdown: Box<dyn Fn() + Send>,
}

fn connect(address: &Address, timeout: Duration) -> Result<Conn, SocketError> {
    match address {
        Address::Tcp { tcp } => {
            use std::net::ToSocketAddrs;
            let addrs: Vec<_> = tcp
                .to_socket_addrs()
                .map_err(|e| error(Reason::BadAddress, format!("{tcp}: {e}")))?
                .collect();
            let mut last = None;
            for a in addrs {
                match TcpStream::connect_timeout(&a, timeout) {
                    Ok(s) => {
                        let (w, k) = (clone_tcp(&s)?, clone_tcp(&s)?);
                        return Ok(Conn {
                            read: Box::new(s),
                            write: Box::new(w),
                            shutdown: Box::new(move || {
                                let _ = k.shutdown(Shutdown::Both);
                            }),
                        });
                    }
                    Err(e) => last = Some(e),
                }
            }
            Err(error(
                Reason::Connect,
                match last {
                    Some(e) => format!("{tcp}: {e}"),
                    None => format!("{tcp}: no address"),
                },
            ))
        }
        #[cfg(unix)]
        Address::Unix { unix } => {
            use std::os::unix::net::UnixStream;
            let path = crate::services::expand(unix);
            let s = UnixStream::connect(&path)
                .map_err(|e| error(Reason::Connect, format!("{}: {e}", path.display())))?;
            let clone = |s: &UnixStream| {
                s.try_clone()
                    .map_err(|e| error(Reason::Connect, e.to_string()))
            };
            let (w, k) = (clone(&s)?, clone(&s)?);
            Ok(Conn {
                read: Box::new(s),
                write: Box::new(w),
                shutdown: Box::new(move || {
                    let _ = k.shutdown(Shutdown::Both);
                }),
            })
        }
        #[cfg(not(unix))]
        Address::Unix { unix } => Err(error(
            Reason::BadAddress,
            format!("{unix}: Unix sockets are not available on this platform"),
        )),
    }
}

fn clone_tcp(s: &TcpStream) -> Result<TcpStream, SocketError> {
    s.try_clone()
        .map_err(|e| error(Reason::Connect, e.to_string()))
}

/// The stream's producer: connect, write `send`, then one item per line (without its `\n` or
/// `\r\n`; invalid UTF-8 replaced) until the other side closes or the script stops listening.
pub fn lines(a: LinesArg, sink: StreamSink<String>) -> Result<(), SocketError> {
    let timeout = Duration::from_millis(a.connect_timeout_ms.unwrap_or(5_000));
    let max = a.max_line_bytes.unwrap_or(1 << 20).max(1);
    let Conn {
        read,
        mut write,
        shutdown,
    } = connect(&a.address, timeout)?;
    sink.on_close(shutdown);
    if let Some(req) = &a.send
        && let Err(e) = write.write_all(req.as_bytes()).and_then(|()| write.flush())
    {
        return if sink.is_closed() {
            Ok(())
        } else {
            Err(error(Reason::Write, e.to_string()))
        };
    }
    let mut reader = BufReader::new(read);
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = match (&mut reader)
            .take(max as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(n) => n,
            // A read the close interrupted is the script's doing, not a failure.
            Err(_) if sink.is_closed() => return Ok(()),
            Err(e) => return Err(error(Reason::Read, e.to_string())),
        };
        if n == 0 {
            return Ok(());
        }
        let ended = line.last() == Some(&b'\n');
        if ended {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
        }
        if line.len() > max {
            return Err(error(
                Reason::LineTooLong,
                format!("a line was longer than {max} bytes"),
            ));
        }
        if sink
            .send_blocking(String::from_utf8_lossy(&line).into_owned())
            .is_err()
        {
            return Ok(());
        }
    }
}

/// Adds `effect-rune/socket.lines`.
pub fn install(host: HostFunctions) -> HostFunctions {
    host.add_stream_blocking("effect-rune/socket.lines", lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn addresses_and_errors_have_the_ts_shapes() {
        let a: LinesArg = serde_json::from_value(json!({
            "address": { "unix": "~/x.sock" }, "send": "hi\n", "maxLineBytes": 10
        }))
        .expect("decodes");
        assert_eq!(
            a.address,
            Address::Unix {
                unix: "~/x.sock".into()
            }
        );
        let t: Address = serde_json::from_value(json!({ "tcp": "127.0.0.1:1" })).expect("tcp");
        assert_eq!(
            t,
            Address::Tcp {
                tcp: "127.0.0.1:1".into()
            }
        );
        assert_eq!(
            serde_json::to_value(error(Reason::LineTooLong, "x")).expect("encodes"),
            json!({ "_tag": "SocketError", "reason": "lineTooLong", "message": "x" })
        );
    }
}
