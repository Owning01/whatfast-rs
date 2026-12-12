//! Protobuf contract of the Whatfast bridge.
//!
//! The message types are generated from `proto/bridge.proto`. The envelope
//! framing (4-byte big-endian length + payload) and the request/response
//! lifecycle live in `transport.rs`, which is still a TODO(port).

#[cfg(feature = "fake")]
pub mod fake;
pub mod local;
pub mod transport;

// The generated enums carry whole payloads: clippy's size heuristic fires on
// the union of the bridge events, not on hand-written code.
#[allow(clippy::large_enum_variant)]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/whatfast.bridge.v1.rs"));
}
pub use generated::*;
