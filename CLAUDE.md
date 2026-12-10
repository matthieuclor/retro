# CLAUDE.md

retro: game console emulators written in Rust and designed for the web first (WebAssembly, WebGPU, wasm SIMD, recompilation to wasm). One console at a time, starting with the Nintendo 64.

Emulators are written from hardware documentation (n64brew.dev for the N64) and from the ideas of existing emulators. Never copy or translate their code line by line: understand the hardware, then write our own implementation shaped for the web.

## Commands

```bash
cargo test --workspace                         # all tests
cargo test -p retro-n64                        # one crate
cargo cov                                      # tests + coverage, fails under 100% lines, alias in .cargo/config.toml
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p retro-web --target wasm32-unknown-unknown -- -D warnings
cargo web                                      # build retro-web to target/wasm32-unknown-unknown/release/retro_web.wasm
bin/web                                        # cargo web, then wasm-opt -O3 into crates/retro-web/www/retro_web.wasm
cargo run --release -p retro-n64 --example bench -- <rom> [fields] [window]   # native ms/field and frame hash per window
node crates/retro-web/bench.mjs <rom> [fields] [window]                       # same measure on the wasm build (after bin/web)
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release -p retro-n64 --example bench
xctrace record --template 'Time Profiler' --output bench.trace --launch -- target/release/examples/bench <rom> 900 900   # samples carry source lines and inlined frames
foreman start -f Procfile.dev                  # runs bin/web on change (watchexec) and bin/serve on http://localhost:8000/ (COOP/COEP headers)
cargo fmt --all
cargo audit
```

## Naming

- One repository, crates in `crates/`, tags per crate: `retro-n64-0.1.0`.
- `retro-<console>`: one crate per console, its chips as internal modules (`cpu`, `rsp`, `rdp`...).
- `retro-cpu-<family>` (`mips`, `m68k`, `z80`, `6502`, `arm`, `sh2`) and `retro-sound-<chip>` (`sn76489`, `ym2612`): shared chips.
- `retro-core` (console trait and shared types), `retro-web` (browser frontend), `retro-test`, `retro-simd`, `retro-dynarec`, `retro-disc`: shared infrastructure.
- Console identifiers, used everywhere: `nes`, `snes`, `n64`, `gb` (Game Boy and Color), `gba`, `nds`, `sms` (Master System and Game Gear), `md`, `mcd`, `32x`, `saturn`, `ps1`, `psp`, `a2600`, `a7800`, `lynx`, `jaguar`, `neogeo`, `3do`.

A shared crate is extracted only when a second console actually needs it; until then the code lives as a module of the console crate.

## Rules

- No comments in code or tests.
- Add crates with `cargo add`, never by editing versions by hand. Ask before adding a new dependency.
- Console crates stay plain Rust libraries with no browser dependency, so they run and are debugged natively; web code goes in `retro-web`.
- `retro-web` talks to JavaScript through a raw wasm ABI: `extern "C"` functions taking and returning numbers and pointers into wasm memory, no bindings crate. They live in `exports.rs`, compiled only for `wasm32`, and only forward to logic tested natively.
- Pure logic is tested with a `#[cfg(test)] mod tests` at the bottom of its file; whole-system behaviour is tested in `tests/` with public test ROMs.
- Performance work is measured with both benches before and after, and must keep every frame hash identical unless a behaviour change is intended.
- A change is done when `cargo fmt`, clippy with `-D warnings` and `cargo cov` (100% line coverage) all pass. CI runs exactly these commands.
