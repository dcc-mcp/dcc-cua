pub mod auth;
pub mod client;
pub mod protocol;

#[cfg(windows)]
pub mod windows_server;

#[cfg(test)]
mod tests;
