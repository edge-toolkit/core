//! What `built` recorded about this binary's build, written by the build script.
#![expect(
    clippy::allow_attributes,
    reason = "the generated file carries its own allow attributes",
)]

include!(concat!(env!("OUT_DIR"), "/built.rs"));
