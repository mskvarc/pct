//! Form parsing and serializing against the WHATWG parser and serializer, and RFC 9651 Display Strings against the RFC.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pct::fuzzing;

fuzz_target!(|data: &[u8]| fuzzing::text_formats(data));
