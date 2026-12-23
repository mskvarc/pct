//! Every SIMD backend the CPU runs against the scalar scanners, on any class and any policies: class scans, counts,
//! escaping, escape checks and decoding.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pct::fuzzing;

fuzz_target!(|data: &[u8]| fuzzing::scanners(data));
