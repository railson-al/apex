//! Daemon: estado da aplicação + servidor JSON-RPC (NDJSON) por IPC local.

mod handlers;
mod term;
mod server;

pub use handlers::Daemon;
pub use server::{handle_conn, serve, MAX_CONNECTIONS, MAX_INFLIGHT_PER_CONN, MAX_LINE_BYTES};
