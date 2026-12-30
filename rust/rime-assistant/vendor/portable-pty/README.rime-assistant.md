# Local portable-pty fix

Source: crates.io `portable-pty` 0.9.0, MIT license (see `LICENSE.md`).
The original manifest, library sources and examples are retained.

Only `src/win/psuedocon.rs` differs from the released source:
the three ConPTY function pointers explicitly use `extern "system"`.
The `shared_library!` macro's `fn` form generates C calling convention
pointers, which corrupt the stack on 32-bit Windows. Its `static` form
allows the correct Win32 function pointer types without changing the loader.

Keep the Windows x64/x86 native console regression in CI. Remove this
vendored dependency when an upstream release includes the ABI correction.
