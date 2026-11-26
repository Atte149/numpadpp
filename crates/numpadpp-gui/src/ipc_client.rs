use numpadpp_core::config::default_socket_path;
use numpadpp_core::ipc::{ClientFrame, DaemonEvent, DaemonStatus, IpcRequest, IpcResponse, ServerFrame};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tracing::{debug, warn};

#[derive(Debug, Clone)]
pub enum UiIpcMessage {
    Connected(DaemonStatus),
    Disconnected,
    Event(DaemonEvent),
}

type PendingMap = Arc<Mutex<HashMap<u64, async_channel::Sender<IpcResponse>>>>;

#[derive(Clone)]
pub struct IpcClient {
    out_tx: mpsc::Sender<ClientFrame>,
    next_id: Arc<AtomicU64>,
    pending: PendingMap,
}

impl IpcClient {
    pub fn spawn(
        socket_path: Option<PathBuf>,
    ) -> (Self, async_channel::Receiver<UiIpcMessage>) {
        let path = socket_path.unwrap_or_else(default_socket_path);
        let (ui_tx, ui_rx) = async_channel::unbounded::<UiIpcMessage>();
        let (out_tx, out_rx) = mpsc::channel::<ClientFrame>();
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let pending_bg = Arc::clone(&pending);

        std::thread::spawn(move || {
            let out_rx = Arc::new(Mutex::new(out_rx));
            loop {
                match UnixStream::connect(&path) {
                    Ok(stream) => {
                        debug!("Подключено к IPC-сокету {}", path.display());
                        run_connection(stream, &out_rx, &pending_bg, &ui_tx);
                        let _ = ui_tx.send_blocking(UiIpcMessage::Disconnected);
                        fail_all_pending(&pending_bg, "Соединение с демоном потеряно");
                    }
                    Err(_) => {
                        let _ = ui_tx.send_blocking(UiIpcMessage::Disconnected);
                        drain_pending_while_offline(&out_rx, &pending_bg);
                    }
                }
                std::thread::sleep(Duration::from_millis(1200));
            }
        });

        let client = Self {
            out_tx,
            next_id: Arc::new(AtomicU64::new(10)),
            pending,
        };
        (client, ui_rx)
    }

    /// Асинхронный запрос к демону (безопасен для `glib::spawn_future_local`, не блокирует UI).
    pub async fn request(&self, req: IpcRequest) -> IpcResponse {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = async_channel::bounded(1);
        if let Ok(mut map) = self.pending.lock() {
            map.insert(id, resp_tx);
        }
        let frame = ClientFrame { id, request: req };
        if self.out_tx.send(frame).is_err() {
            return IpcResponse::Error {
                message: "Клиент IPC остановлен".into(),
            };
        }
        match resp_rx.recv().await {
            Ok(resp) => resp,
            Err(_) => IpcResponse::Error {
                message: "Нет ответа от демона".into(),
            },
        }
    }

    pub fn send_fire_and_forget(&self, req: IpcRequest) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let _ = self.out_tx.send(ClientFrame { id, request: req });
    }
}

fn fail_all_pending(pending: &PendingMap, msg: &str) {
    if let Ok(mut map) = pending.lock() {
        for (_, tx) in map.drain() {
            let _ = tx.try_send(IpcResponse::Error {
                message: msg.to_string(),
            });
        }
    }
}

fn drain_pending_while_offline(
    out_rx: &Arc<Mutex<mpsc::Receiver<ClientFrame>>>,
    pending: &PendingMap,
) {
    if let Ok(rx) = out_rx.lock() {
        while let Ok(frame) = rx.try_recv() {
            if let Ok(mut map) = pending.lock()
                && let Some(tx) = map.remove(&frame.id)
            {
                let _ = tx.try_send(IpcResponse::Error {
                    message: "Фоновый демон не запущен".into(),
                });
            }
        }
    }
}

fn run_connection(
    mut write_stream: UnixStream,
    out_rx: &Arc<Mutex<mpsc::Receiver<ClientFrame>>>,
    pending: &PendingMap,
    ui_tx: &async_channel::Sender<UiIpcMessage>,
) {
    let Ok(read_stream) = write_stream.try_clone() else {
        return;
    };

    // Сразу подписываемся на push-события демона (id = 1)
    let sub = ClientFrame {
        id: 1,
        request: IpcRequest::SubscribeEvents,
    };
    if write_json_line(&mut write_stream, &sub).is_err() {
        return;
    }

    let stop_writer = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_writer_bg = Arc::clone(&stop_writer);
    let out_rx_bg = Arc::clone(out_rx);

    let writer_handle = std::thread::spawn(move || {
        while !stop_writer_bg.load(Ordering::Relaxed) {
            let next = {
                let Ok(rx) = out_rx_bg.lock() else {
                    break;
                };
                rx.recv_timeout(Duration::from_millis(120))
            };
            match next {
                Ok(frame) => {
                    if write_json_line(&mut write_stream, &frame).is_err() {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });

    let mut reader = BufReader::new(read_stream);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<ServerFrame>(trimmed) {
                    Ok(ServerFrame::Response { id, payload }) => {
                        if id == 1 {
                            if let IpcResponse::Subscribed { status } = payload {
                                let _ = ui_tx.send_blocking(UiIpcMessage::Connected(status));
                            }
                            continue;
                        }
                        if let Ok(mut map) = pending.lock()
                            && let Some(tx) = map.remove(&id)
                        {
                            let _ = tx.try_send(payload);
                        }
                    }
                    Ok(ServerFrame::Event { payload }) => {
                        let _ = ui_tx.send_blocking(UiIpcMessage::Event(payload));
                    }
                    Err(err) => {
                        warn!("Некорректный фрейм от демона: {}", err);
                    }
                }
            }
            Err(_) => break,
        }
    }

    stop_writer.store(true, Ordering::Relaxed);
    let _ = writer_handle.join();
}

fn write_json_line(stream: &mut UnixStream, frame: &ClientFrame) -> std::io::Result<()> {
    let mut s = serde_json::to_string(frame)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    s.push('\n');
    stream.write_all(s.as_bytes())?;
    stream.flush()
}
