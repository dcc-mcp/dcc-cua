pub mod auth;
pub mod client;
pub mod launcher;
pub mod protocol;

#[cfg(windows)]
pub mod windows_server;

#[cfg(test)]
mod tests;
