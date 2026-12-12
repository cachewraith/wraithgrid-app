//! Web access (the relay) in Rust: end-to-end encryption, the sealed messages a paired web app
//! and this desktop exchange, the server's relay frames, and how chats are sized into frames.
//! Pure and stateless (beyond replay counters); ports of the TS the web app shares:
//! - [`crypto`], from src/shared/relay/crypto.ts
//! - [`messages`], from src/shared/relay/messages.ts
//! - [`wire`], from src/renderer/lib/relay/wire.ts
//! - [`server`], from wraithgrid-protocol src/relay.ts (frames, pairings, tickets)

pub mod crypto;
mod js;
pub mod messages;
pub mod server;
pub mod wire;

#[cfg(test)]
mod ts_vectors;
