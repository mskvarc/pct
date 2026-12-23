//! RFC 8187 extended values against the oracle under every leniency, their decoding in every charset, and RFC 2231
//! assembly against the oracle, in two orders and through encoding.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pct::fuzzing;

fuzz_target!(|data: &[u8]| fuzzing::parameters(data));
