use anyhow::{Context, Result};
use numpadpp_core::ipc::{ClientFrame, DaemonEvent, IpcRequest, IpcResponse, ServerFrame};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{debug, info, warn};

pub struct DaemonCommand {
    pub request: IpcRequest,
    pub reply: oneshot::Sender<IpcResponse>,
}

pub struct IpcServer {
    socket_path: PathBuf,
    listener: UnixListener,
}

impl IpcServer {
    pub fn bind(socket_path: PathBuf) -> Result<Self> {
        if let Some(parent) = socket_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Не удалось создать {}", parent.display()))?;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
        if socket_path.exists() {
            let _ = fs::remove_file(&socket_path);
        }
        let listener = UnixListener::bind(&socket_path)
            .with_context(|| format!("Не удалось открыть Unix-сокет {}", socket_path.display()))?;
        let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));
        info!("IPC-сокет готов: {}", socket_path.display());
        Ok(Self {
            socket_path,
            listener,
        })
    }

    pub async fn run(
        self,
        cmd_tx: mpsc::Sender<DaemonCommand>,
        event_tx: broadcast::Sender<DaemonEvent>,
    ) {
        loop {
            match self.listener.accept().await {
                Ok((stream, _addr)) => {
                    let cmd = cmd_tx.clone();
                    let ev = event_tx.clone();
                    tokio::spawn(async move {
                        if let Err(err) = handle_client(stream, cmd, ev).await {
                            debug!("IPC-клиент отключился: {}", err);
                        }
                    });
                }
                Err(err) => {
                    warn!("Ошибка accept на IPC-сокете: {}", err);
                }
            }
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket_path);
    }
}

async fn handle_client(
    stream: UnixStream,
    cmd_tx: mpsc::Sender<DaemonCommand>,
    event_tx: broadcast::Sender<DaemonEvent>,
) -> Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let mut event_rx: Option<broadcast::Receiver<DaemonEvent>> = None;

    loop {
        line.clear();
        tokio::select! {
            read_res = reader.read_line(&mut line) => {
                let n = read_res?;
                if n == 0 {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let frame: ClientFrame = match serde_json::from_str(trimmed) {
                    Ok(f) => f,
                    Err(err) => {
                        let resp = ServerFrame::Response {
                            id: 0,
                            payload: IpcResponse::Error {
                                message: format!("Некорректный JSON: {err}"),
                            },
                        };
                        write_frame(&mut write_half, &resp).await?;
                        continue;
                    }
                };

                let is_subscribe = matches!(frame.request, IpcRequest::SubscribeEvents);
                let (reply_tx, reply_rx) = oneshot::channel();
                if cmd_tx
                    .send(DaemonCommand {
                        request: frame.request,
                        reply: reply_tx,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
                let payload = match reply_rx.await {
                    Ok(p) => p,
                    Err(_) => IpcResponse::Error {
                        message: "Демон завершает работу".into(),
                    },
                };

                if is_subscribe {
                    event_rx = Some(event_tx.subscribe());
                }

                let resp = ServerFrame::Response {
                    id: frame.id,
                    payload,
                };
                write_frame(&mut write_half, &resp).await?;
            }
            ev = async {
                match &mut event_rx {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match ev {
                    Ok(payload) => {
                        let msg = ServerFrame::Event { payload };
                        write_frame(&mut write_half, &msg).await?;
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        debug!("IPC-клиент пропустил {} событий", skipped);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    Ok(())
}

async fn write_frame<W: AsyncWriteExt + Unpin>(writer: &mut W, frame: &ServerFrame) -> Result<()> {
    let mut encoded = serde_json::to_string(frame)?;
    encoded.push('\n');
    writer.write_all(encoded.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use numpadpp_core::ipc::{DaemonMode, DaemonStatus};
    use tempfile::tempdir;

    #[tokio::test]
    async fn unix_socket_request_response_and_event_push() {
        let dir = tempdir().unwrap();
        let sock = dir.path().join("test.sock");
        let server = IpcServer::bind(sock.clone()).unwrap();
        let (cmd_tx, mut cmd_rx) = mpsc::channel::<DaemonCommand>(8);
        let (ev_tx, _) = broadcast::channel::<DaemonEvent>(16);
        let ev_tx_server = ev_tx.clone();

        let server_task = tokio::spawn(async move {
            server.run(cmd_tx, ev_tx_server).await;
        });

        let dummy_status = DaemonStatus {
            mode: DaemonMode::Unbound,
            active_profile: "Основной".into(),
            profiles: vec!["Основной".into()],
            bound_device: None,
            connected_usb_port: None,
            connected_kbd_node: None,
            passthrough: false,
            grab_active: false,
        };
        let status_for_handler = dummy_status.clone();
        let handler_task = tokio::spawn(async move {
            while let Some(cmd) = cmd_rx.recv().await {
                let resp = match cmd.request {
                    IpcRequest::SubscribeEvents => IpcResponse::Subscribed {
                        status: status_for_handler.clone(),
                    },
                    IpcRequest::GetStatus => IpcResponse::Status {
                        status: status_for_handler.clone(),
                    },
                    _ => IpcResponse::Ok,
                };
                let _ = cmd.reply.send(resp);
            }
        });

        let stream = UnixStream::connect(&sock).await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);

        let sub_req = serde_json::to_string(&ClientFrame {
            id: 1,
            request: IpcRequest::SubscribeEvents,
        })
        .unwrap();
        w.write_all(format!("{sub_req}\n").as_bytes()).await.unwrap();

        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let frame: ServerFrame = serde_json::from_str(line.trim()).unwrap();
        match frame {
            ServerFrame::Response {
                id: 1,
                payload: IpcResponse::Subscribed { status },
            } => assert_eq!(status.active_profile, "Основной"),
            other => panic!("unexpected: {other:?}"),
        }

        ev_tx
            .send(DaemonEvent::KeyActivity {
                key_name: "KEY_KP7".into(),
                key_code: 71,
                pressed: true,
                action_summary: Some("Терминал".into()),
            })
            .unwrap();

        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let pushed: ServerFrame = serde_json::from_str(line.trim()).unwrap();
        match pushed {
            ServerFrame::Event {
                payload: DaemonEvent::KeyActivity { key_name, .. },
            } => assert_eq!(key_name, "KEY_KP7"),
            other => panic!("unexpected push: {other:?}"),
        }

        server_task.abort();
        handler_task.abort();
    }
}
