use crate::{AnyfileError, IpcRequest, IpcResponse, Result};
use interprocess::local_socket::prelude::*;
pub use interprocess::local_socket::traits::ListenerExt;
use interprocess::local_socket::{GenericNamespaced, Listener, ListenerOptions, Stream};
use serde::{de::DeserializeOwned, Serialize};
use std::io::{Read, Write};

/// Maximum single IPC message size (16 MiB).
const MAX_IPC_FRAME_BYTES: usize = 16 * 1024 * 1024;

pub const DEFAULT_IPC_NAME: &str = "anyfile.sock";

/// Binds a local socket listener (named pipe on Windows, local socket on Unix).
pub fn bind_ipc(socket_name: &str) -> Result<Listener> {
    let name = socket_name.to_ns_name::<GenericNamespaced>()?;
    let listener = ListenerOptions::new().name(name).create_sync()?;
    Ok(listener)
}

/// Sends a single `IpcRequest` to the daemon and reads its `IpcResponse`.
pub fn send_ipc(socket_name: &str, req: &IpcRequest) -> Result<IpcResponse> {
    let name = socket_name.to_ns_name::<GenericNamespaced>()?;
    let mut stream = Stream::connect(name).map_err(|_| AnyfileError::DaemonUnavailable)?;
    write_frame(&mut stream, req)?;
    read_frame(&mut stream)
}

pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> Result<()> {
    let payload = postcard::to_allocvec(msg)?;
    if payload.len() > MAX_IPC_FRAME_BYTES {
        return Err(AnyfileError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "IPC payload exceeds maximum frame size",
        )));
    }
    let len = (payload.len() as u32).to_le_bytes();
    writer.write_all(&len)?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> Result<T> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_IPC_FRAME_BYTES {
        return Err(AnyfileError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "IPC frame exceeds maximum allowed size",
        )));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    let msg = postcard::from_bytes(&buf)?;
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn ipc_client_server_roundtrip() {
        let sock_name = format!("anyfile-test-{}.sock", std::process::id());
        let listener = bind_ipc(&sock_name).expect("bind ipc listener");

        let handle = thread::spawn(move || {
            let mut conn = listener.incoming().next().unwrap().unwrap();
            let req: IpcRequest = read_frame(&mut conn).unwrap();
            assert_eq!(req, IpcRequest::Ping);
            write_frame(&mut conn, &IpcResponse::Pong).unwrap();
        });

        let resp = send_ipc(&sock_name, &IpcRequest::Ping).expect("send ping");
        assert_eq!(resp, IpcResponse::Pong);
        handle.join().unwrap();
    }
}
