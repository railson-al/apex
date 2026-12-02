//! Daemon: estado da aplicação + servidor JSON-RPC (NDJSON) por IPC local.

mod handlers;
mod server;

pub use handlers::Daemon;
pub use server::serve;
