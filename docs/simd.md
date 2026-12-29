# The SIMD code of `pct`

This page is for people who want to read, judge or change the SIMD code. It assumes that you know roughly what a vector, a mask and a byte shuffle are. If you don't, the [short version](../README.md#what-makes-it-fast) is a better start.

## What it is built for

More than half of the path segments, names and values in [the benchmarked URLs](benchmarks.md#inputs) have 8 bytes or fewer. About 95% of all of these parts need no change, for encoding as well as for decoding. Most of the design follows from that.

- The first question is always whether there is anything to do. For most text, the answer ends the call.
- Text below 64 bytes has code of its own, picked by the length. From four bytes on, a text that doesn't fill a vector is read in two pieces, from its beginning and from its end, which may overlap.
- The places of the escapes never pick the code for a short text. They change from text to text, and the CPU would keep guessing that branch wrong.

## Set lookup

A `Set` has one bit for each ASCII character. These 16 bytes are the lookup table as they are.

```text
stays = set[b >> 3] & bit[b & 7]
```

For a byte `b`, that is two shuffles and an `and`, whatever the set has in it. A common alternative has two tables, one for each half of the byte. The lookup is as fast, but the tables have to be computed from the set and passed around with it. With them, what a call passes on grew to 144 bytes, and on x86 copying that took about half the time of a short call.

## Encoding

Every escape moves what follows by two bytes. `pct` handles that with a table of prepared shuffles, and the mask of the bytes that stay is the index. This is `a?bc`, where only the `?` is escaped.

```text
place 0 1 2 3  4 5 6 7  8 9 10 11 12
from  a ? b c  6 3 6 6  1 F 2  3  %
take  0 12 5 9 2 3
to    a %  3 F b c
```

The source has the bytes, their high digits, their low digits and a `%`. The table entry also has the length of the output, so `pct` stores a full vector and moves the pointer by that length. There is no branch for each byte, and one lookup takes the same time however many of its bytes are escaped.

Most kernels do this for eight bytes with 256 entries. SSSE3 and WebAssembly take four bytes with 16 entries when the text is below 64 bytes. Long text has a loop that copies while there is nothing to escape. With AVX2 and NEON there is another one for text where every byte is escaped.

## Checking

Two hex digits have to follow every `%`. With a mask `p` for the `%` and a mask `h` for the hex digits, that is arithmetic on integers.

```text
wrong = (p << 1 | p << 2) & !h
```

Long text does this for 64 bytes at once and carries the top two bits into the next block.

## Decoding

Each hex digit gets its value once, and the two of an escape are combined in the place of the `%`. A prepared shuffle then drops the digits, with 256 entries for every eight bytes.

The check runs on the same vectors. What to do with a wrong escape is a type parameter of the kernel, so text that is already a `Pct` doesn't pay for the check.

## Query strings

The parser makes four masks for up to 64 bytes and keeps them from pair to pair. Three of them mark the `&`, the `=` and the escapes. The fourth has the escapes and the bytes beyond ASCII. A name or value with nothing in it needs neither decoding nor a check for UTF-8.

## Instruction sets

| Target | Kernels | Vector |
|---|---|--:|
| x86 | AVX2 | 32&nbsp;bytes |
| x86 | SSSE3 | 16&nbsp;bytes |
| x86 | SSE2, with kernels of its own | 16&nbsp;bytes |
| AArch64 | NEON | 16&nbsp;bytes |
| WebAssembly | SIMD128, if the build enables it | 16&nbsp;bytes |

On x86 with `std`, the CPU is asked once and the answer is kept in an atomic. Without `std`, the features of the build decide. Every other target runs [portable code](../src/scan/portable.rs).

The [kernels](../src/scan/simd) are written once, over traits for the vectors. SSE2 is the exception, because it has no byte shuffle. It finds the bytes that need attention by comparisons, handles most of them one by one, and copies what lies between them in blocks.

## Why the `unsafe` code is sound

- A vector type can only be made where the CPU has its instructions. So having a value of it is the proof that they may run.
- No kernel reads outside the text. A test places texts at the edge of a page that can't be read.
- Every kernel is compared with a simple loop. Miri runs the x86 kernels, but it can't run those for NEON.

## What didn't work

- Calling [`memchr`](https://crates.io/crates/memchr) for every search. `pct` still uses it for text over 160 bytes, but for a few bytes the call takes longer than the comparison.
- Looking for the first `%` and checking only the rest. The length of the rest is different for each text, so the next branch was often guessed wrong.
- Writing single escapes one by one when there are few. That was about 1.3 times as fast for long text with 5% of escapes, and slower from 10% on.
- A level for SSE4.2. It gained next to nothing for 35&nbsp;KB of code.
- Closures in the kernels. The compiler may leave one out of line, without the CPU features of its caller, and then every instruction in it becomes a call. The check once took 47 times as long because of that. A CI job now looks for it.

There are also kernels for AVX-512, behind `--cfg pct_avx512`. They haven't been timed on such a CPU, so no build uses them by default.
