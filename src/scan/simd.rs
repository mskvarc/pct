//! The vector backends: the kernels, written once over the vector traits in one module per operation, and one module per
//! architecture that compiles them with its features.
//!
//! The parent module declares this one only for the targets that its `cfg_if!` names, so the architecture alone picks a
//! backend here: such a build on AArch64 is little-endian with NEON, on x86 it has SSE2, and on WebAssembly SIMD128.

/// Runs `$body`, which uses the instructions of the vector whose value is in scope.
///
/// Intrinsics need `unsafe` outside a function compiled with their feature, even where the target enables it, and a
/// trait method cannot carry a feature. A vector value is the proof instead: it is made only by a function compiled
/// with the vector's feature, which runs only where the CPU has it, or in the NEON backend, which is built only where
/// the target enables NEON. SIMD128 intrinsics are safe to call, so the WebAssembly backend needs neither macro.
///
/// The macro's safety argument covers the CPU feature and nothing else, so `$body` reads no pointer. A load writes its
/// own `unsafe` block, whose safety comment also says why the bytes it reads are there.
#[cfg(not(target_arch = "wasm32"))]
macro_rules! vector_op {
    ($body:expr) => {{
        #[expect(unsafe_code, reason = "vector intrinsics outside a function compiled with their feature")]
        // SAFETY: a value of the vector type in scope exists only where the CPU has the vector's feature.
        let value = unsafe { $body };
        value
    }};
}

/// Calls `$call`, a function compiled with a feature the CPU has: the target enables it, as the `cfg_if!` of
/// the parent module states for the architecture of the calling module, or it was detected at runtime.
///
/// The module documentation of each backend that uses it says, for every call, which of the two holds: NEON is enabled
/// by every target of its backend; on x86 SSE2 is, every other level comes from its detection, and the entries the
/// tests compare are kept only where their level was detected.
#[cfg(not(target_arch = "wasm32"))]
macro_rules! feature_call {
    ($call:expr) => {{
        #[expect(unsafe_code, reason = "calls a function compiled with a target feature")]
        // SAFETY: the calling backend's module documentation states, for each call, that the target enables the
        // callee's features or that they were detected on this CPU.
        let value = unsafe { $call };
        value
    }};
}

#[cfg(feature = "alloc")]
use crate::scan::split::{Sequence, sequence};
use crate::scan::{AsciiBits, Escapes, Filled, Room, Slot, Spelling, mode::Valid, room_for, scalar};
#[cfg(feature = "alloc")]
use alloc::vec::Vec;

pub(crate) mod decoder;
pub(crate) mod encoder;
mod load;
#[cfg(target_arch = "aarch64")]
pub(crate) mod neon;
#[cfg(feature = "alloc")]
pub(crate) mod split;
pub(crate) mod stops;
mod tables;
pub(crate) mod validator;
mod vector;
#[cfg(target_arch = "wasm32")]
pub(crate) mod wasm;
mod wide;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub(crate) mod x86;

/// The scalar loops that the SSE2 level takes count as used in every build of a vector backend: NEON and SIMD128 take
/// them only in the tests that compare the backends.
const _: (Decode, Encode, EscapeSmall) = (scalar::decode::<Valid>, scalar::encode, scalar::escape_small::<{ room_for(4) }>);
/// The same for the one that needs an allocator.
#[cfg(feature = "alloc")]
const _: fn(&[u8], AsciiBits, Spelling) -> Vec<u8> = scalar::escape_to_vec;
/// The splitter of the portable backend counts as used too: a vector backend takes it only in the tests that compare
/// its own with it.
#[cfg(feature = "alloc")]
const _: fn(&[u8]) -> Sequence = sequence;
/// A decoder of long input.
type Decode = fn(&[u8], &mut Room<'_>) -> Filled;
/// An escaping of long input.
type Encode = fn(&[u8], &Escapes, &mut Room<'_>) -> (usize, usize);
/// An escaping of short input.
type EscapeSmall = fn(&[u8], AsciiBits, Spelling, Slot<'_, { room_for(4) }>) -> usize;

/// The backend of this architecture.
#[cfg(target_arch = "aarch64")]
pub(crate) use crate::scan::simd::neon as backend;
/// The backend of this architecture.
#[cfg(target_arch = "wasm32")]
pub(crate) use crate::scan::simd::wasm as backend;
/// The backend of this architecture.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub(crate) use crate::scan::simd::x86 as backend;
