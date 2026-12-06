use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;

use crate::protocol::{ClientCommand, ServerEvent};

#[derive(Debug)]
pub enum ClientEvent {
    Connected,
    Disconnected(String),
    Server(ServerEvent),
}

pub fn spawn_client(
    socket_path: PathBuf,
    event_tx: mpsc::UnboundedSender<ClientEvent>,
    mut cmd_rx: mpsc::UnboundedReceiver<ClientCommand>,
) {
    tokio::spawn(async move {
        loop {
            match UnixStream::connect(&socket_path).await {
                Ok(stream) => {
                    let _ = event_tx.send(ClientEvent::Connected);
                    let (read_half, mut write_half) = stream.into_split();
                    let mut reader = BufReader::new(read_half);
                    let mut line = String::new();

                    let reason = loop {
                        tokio::select! {
                            read_res = reader.read_line(&mut line) => {
                                match read_res {
                                    Ok(0) => break "WSJT-X closed connection".to_string(),
                                    Ok(_) => {
                                        let trimmed = line.trim();
                                        if !trimmed.is_empty() {
                                            match serde_json::from_str::<ServerEvent>(trimmed) {
                                                Ok(ev) => {
                                                    let _ = event_tx.send(ClientEvent::Server(ev));
                                                }
                                                Err(e) => {
                                                    let _ = event_tx.send(ClientEvent::Server(ServerEvent::Error {
                                                        cmd: "parse".to_string(),
                                                        message: format!("JSON parse error: {e}"),
                                                    }));
                                                }
                                            }
                                        }
                                        line.clear();
                                    }
                                    Err(e) => break format!("Read error: {e}"),
                                }
                            }
                            maybe_cmd = cmd_rx.recv() => {
                                match maybe_cmd {
                                    Some(cmd) => {
                                        if let Ok(mut json) = serde_json::to_string(&cmd) {
                                            json.push('\n');
                                            if let Err(e) = write_half.write_all(json.as_bytes()).await {
                                                break format!("Write error: {e}");
                                            }
                                            let _ = write_half.flush().await;
                                        }
                                    }
                                    None => return,
                                }
                            }
                        }
                    };
                    let _ = event_tx.send(ClientEvent::Disconnected(reason));
                }
                Err(e) => {
                    let _ = event_tx.send(ClientEvent::Disconnected(format!(
                        "Waiting for {} ({e})",
                        socket_path.display()
                    )));
                    // Drain stale commands while disconnected so we don't fire old actions on reconnect
                    while cmd_rx.try_recv().is_ok() {}
                }
            }

            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}
