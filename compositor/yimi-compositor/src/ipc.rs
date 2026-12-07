//! NDJSON IPC server for the Shell.
//!
//! Connections are handled on their own threads. Queries/commands are forwarded
//! into the calloop thread (the only place that owns `State`), while subscribers
//! receive serialized event lines directly from the compositor thread.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
};

use serde_json::Value;
use smithay::reexports::calloop::channel::Sender as LoopSender;
use yimi_compositor_ipc::{EventMessage, Request, Response};

/// A request plus the channel used to write its response back to the client.
pub struct IpcRequest {
    pub request: Request,
    pub reply: mpsc::Sender<String>,
}

#[derive(Clone)]
pub struct IpcHandle {
    subscribers: Arc<Mutex<Vec<mpsc::Sender<String>>>>,
    path: PathBuf,
}

impl IpcHandle {
    #[cfg(test)]
    pub fn for_test() -> Self {
        Self {
            subscribers: Arc::new(Mutex::new(Vec::new())),
            path: PathBuf::new(),
        }
    }
    pub fn broadcast(&self, event: &str, data: Value) {
        let line = match serde_json::to_string(&EventMessage {
            event: event.to_string(),
            data,
        }) {
            Ok(line) => line,
            Err(err) => {
                tracing::warn!(?err, "failed to serialize IPC event");
                return;
            }
        };
        let mut subscribers = self.subscribers.lock().unwrap();
        subscribers.retain(|sender| sender.send(line.clone()).is_ok());
    }
}

impl Drop for IpcHandle {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn start(
    path: &Path,
    loop_sender: LoopSender<IpcRequest>,
) -> Result<IpcHandle, Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.exists() {
        // Only remove a stale socket; if a live compositor owns it, refuse to
        // steal it from the second instance.
        if UnixStream::connect(path).is_ok() {
            return Err(format!("IPC socket already in use: {}", path.display()).into());
        }
        std::fs::remove_file(path)?;
    }

    let listener = UnixListener::bind(path)?;
    let subscribers: Arc<Mutex<Vec<mpsc::Sender<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let thread_subscribers = subscribers.clone();
    let path_owned = path.to_path_buf();

    thread::Builder::new()
        .name("yimi-compositor-ipc".to_string())
        .spawn(move || {
            tracing::info!(socket = %path_owned.display(), "IPC listening");
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        let subscribers = thread_subscribers.clone();
                        let loop_sender = loop_sender.clone();
                        thread::spawn(move || handle_client(stream, subscribers, loop_sender));
                    }
                    Err(err) => tracing::warn!(?err, "IPC accept failed"),
                }
            }
        })?;

    Ok(IpcHandle {
        subscribers,
        path: path.to_path_buf(),
    })
}

fn handle_client(
    mut stream: UnixStream,
    subscribers: Arc<Mutex<Vec<mpsc::Sender<String>>>>,
    loop_sender: LoopSender<IpcRequest>,
) {
    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let reader = BufReader::new(read_stream);

    for line in reader.lines() {
        let Ok(line) = line else {
            return;
        };
        if line.trim().is_empty() {
            continue;
        }
        let request: Request = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(err) => {
                let _ = write_line(&mut stream, &Response::error(0, err.to_string()));
                continue;
            }
        };

        if request.method == yimi_compositor_ipc::METHOD_SUBSCRIBE {
            let (sender, receiver) = mpsc::channel::<String>();
            subscribers.lock().unwrap().push(sender);
            if write_line(&mut stream, &Response::ok(request.id, Value::Null)).is_err() {
                return;
            }
            // This thread becomes a writer; the compositor broadcasts events
            // through the channel until the connection breaks.
            for event in receiver {
                if writeln!(stream, "{event}").is_err() {
                    break;
                }
                let _ = stream.flush();
            }
            return;
        }

        let (reply, receiver) = mpsc::channel::<String>();
        // Acknowledge before dispatch: the event loop may terminate the process
        // immediately after accepting quit, before this worker can write back.
        if request.method == yimi_compositor_ipc::METHOD_QUIT {
            if write_line(&mut stream, &Response::ok(request.id, Value::Null)).is_ok() {
                let _ = loop_sender.send(IpcRequest { request, reply });
            }
            return;
        }
        if loop_sender.send(IpcRequest { request, reply }).is_err() {
            return;
        }
        match receiver.recv() {
            Ok(response) => {
                if writeln!(stream, "{response}").is_err() {
                    return;
                }
                let _ = stream.flush();
            }
            Err(_) => return,
        }
    }
}

fn write_line(stream: &mut UnixStream, response: &Response) -> std::io::Result<()> {
    writeln!(stream, "{}", serde_json::to_string(response)?)?;
    stream.flush()
}
