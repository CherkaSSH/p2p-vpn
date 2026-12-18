//! The same modules are compiled into the VPN and checked as a single Verus crate.
//! Keep external I/O, clocks, and storage adapters outside this boundary.
#![cfg_attr(verus_keep_ghost, verus::untrusted)]

pub mod buffer;
pub mod bulk;
pub mod checksum;
pub mod device;
pub mod egress;
pub mod filter;
pub mod flow;
pub mod fragment;
pub mod frame;
pub mod ingress;
pub mod ipv4;
pub mod lane;
pub mod offload;
pub mod reorder;
pub mod route;
pub mod send;
pub mod stream;
pub mod task;
pub mod track;
pub mod writer;
