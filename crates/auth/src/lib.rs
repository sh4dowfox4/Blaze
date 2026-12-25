//! Microsoft, Xbox, XSTS and Minecraft sign-in.

mod api;
mod endpoints;
mod session;
mod store;

pub use endpoints::AuthEndpoints;
pub use session::{Auth, DeviceCode, Session, Tokens};
pub use store::TokenStore;
