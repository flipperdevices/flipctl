//! Where flipctl's socket is: the user's runtime directory, which the server binds
//! in, a client asks in, and a hosted app's compositor makes its own beside.

use std::path::PathBuf;

/// The socket's name in the runtime directory.
pub const SOCKET: &str = "flipctl.sock";

/// The user's runtime directory, or where systemd puts it when the environment does
/// not say.
pub(crate) fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })))
}

pub fn socket_path() -> PathBuf {
    runtime_dir().join(SOCKET)
}
