# ZILCK

**ZILCK** is the ZIL Compilation Kit: a compiler and assembler, written in Rust, that turns ZIL source into Z-machine story files.

ZIL is the Zork Implementation Language, the language Infocom used to write its interactive fiction. Historically, getting from ZIL source to a playable story file took two tools: a compiler (ZILCH) that produced assembly, and an assembler (ZAP) that produced the story file. ZILCK aims to be both of those in one binary. Hence "kit" and not just "compiler."

## Where things stand

Right at the start. The project builds and the binary will happily tell you its version number, and that's about it. Nothing compiles yet.

Here's the road I'm planning to walk, roughly in order:

1. A hello-world `.z3` that runs in a standard interpreter.
2. A small original game with rooms, objects, and a minimal parser.
3. Zork I, compiled from its original source and playable to the end.
4. Other version 3 Infocom titles.
5. Versions 4 and 5 (with 7 and 8 coming along for the ride).
6. Version 6, someday. It's a very different beast and it's parked for now.

## What I'm aiming for

- **One binary, no runtime dependencies.** It should build cleanly on Windows, macOS, and Linux, and eventually for WebAssembly.
- **Library first.** The compiler is a library with a thin command-line wrapper on top, so editors and other tools can use it directly.
- **Old and new source alike.** That means new ZIL projects as well as Infocom's historical source, which leans heavily on compile-time MDL macros.

## How it's being built

ZILCK is an independent implementation. It's built from public documentation: the Z-Machine Standards Document, *The MDL Programming Language*, Infocom's own *Learning ZIL*, and the public documentation for ZILF. It doesn't borrow code from Infocom's original tools or from ZILF. ZILF does serve as the yardstick, though: when the documentation is ambiguous about how something should behave, what ZILF does is the answer.

No Infocom game source lives in this repository, and none ever will.

## Building

You'll need a recent stable Rust toolchain.

```sh
cargo build
cargo test
cargo run -- --version
```

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
