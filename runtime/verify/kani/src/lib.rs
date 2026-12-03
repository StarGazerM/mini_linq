//! Kani harnesses for the runtime laws that certify and doc/formal take as
//! premises. Every harness calls the production code through its public API.
#![cfg(kani)]

mod codec;
mod lengths;
mod order_key;
mod provider;
mod refine;
mod routing;
mod scan;
mod stubs;
