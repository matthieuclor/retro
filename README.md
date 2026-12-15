# retro

Game console emulators written in Rust and designed for the web first: WebAssembly, WebGPU, wasm SIMD and recompilation to wasm. One crate per console, starting with the Nintendo 64.

## Why

Most emulators are native programs ported to the browser afterwards. In WebAssembly they lose what made them fast: their dynamic recompilers cannot emit native code, their renderers rely on Vulkan or desktop OpenGL, and their SIMD code targets SSE or NEON.

retro takes the opposite approach. Each console is written for the browser from the start:

- the CPU recompiles hot code to WebAssembly modules, compiled to native code by the browser
- the RSP recompiles its microcode to WebAssembly too, vector instructions included as wasm SIMD
- the RDP renders on its own thread, in parallel with the CPU and the RSP, and waits only for the memory pages they share
- vector units use wasm SIMD (`simd128`), with SSE and NEON for native builds
- the emulator runs in a Web Worker, with threads through `SharedArrayBuffer`

Every console crate is still a plain Rust library with no browser dependency, so it builds, runs and is debugged natively too.

## Status

Early work. The Nintendo 64 is the first console.

| Crate | Console | State |
| --- | --- | --- |
| `retro-n64` | Nintendo 64 | ROM loading, memory map, boot through the cartridge IPL3 (CIC 6105 games resume after it with the state it leaves behind), VR4300 interpreter (MIPS III, COP0 with the 32-entry TLB and its refill, invalid and modification exceptions, COP1 floating point with rounding modes, FCSR flags and traps, exceptions, timer interrupt), video beam timed by the NTSC, PAL or MPAL video clock, VI interrupt and framebuffer scanout (16 and 32 bits, scaling, interlacing), MI interrupts, PI DMA timed by the cartridge domain settings and the PI write latch, SI DMA with the PIF joybus frame, standard controllers, Controller Pak, Rumble Pak, saves on 4K or 16K EEPROM, 32K, 96K banked or 128K SRAM and 128K FlashRAM, AI DMA with the two-buffer queue, interrupt and DAC rate, RSP scalar core with SP DMA, halt, break and signals, RSP vector unit (every load and store, multiply-accumulate, add, compare, clip, reciprocal and square root), RDP command processor (DPC registers, RDRAM and XBUS command lists, full sync interrupt) with an edge walker (subscanlines, scissor, attribute setup) and a 1-cycle and 2-cycle pipeline (shade, color combiner, chroma key, blender, Z-buffer, coverage, dithering), textures (TMEM loads, tiles with clamp, mirror and mask, perspective correction, bilinear filtering, TLUT, YUV conversion, mip-mapping with LOD, detail and sharpen) plus fill and copy modes. 91 CPU, COP0 and COP1 test ROMs and 49 RSP test ROMs of PeterLemon/N64 pass; 6 ROMs probing undocumented reserved vector opcodes still differ |
| `retro-web` | Browser | WebAssembly module for `wasm32-wasip1-threads` with a raw ABI (no bindings crate, a minimal WASI shim, shared memory, the RDP on a second worker, `simd128`, optimized by `wasm-opt`) and a demo page: emulation in a Web Worker drawing to an OffscreenCanvas, sound resampled to the output rate and played by an AudioWorklet from a shared ring buffer that also paces the emulation, keyboard and standard gamepads with rumble, saves and Controller Pak handed to the host page through callbacks (the demo keeps them in IndexedDB), live performance metrics. Shipped as the `retro-web` npm package |

The roadmap for the N64:

1. ROM loading
2. Memory map and bus: RDRAM, MI, PI, SI, VI, AI, RI, cartridge, high-level boot
3. VR4300 CPU interpreter, validated with public test ROMs
4. Event scheduler and timing
5. RSP coprocessor with portable SIMD
6. Software RDP renderer, the accuracy reference
7. Audio, controllers and saves
8. Browser frontend: Web Worker, OffscreenCanvas, AudioWorklet, Gamepad API
9. RDP on its own thread, synchronized per memory page
10. MIPS to WebAssembly recompiler, for the CPU and the RSP
11. Game compatibility

## Approach

Emulators are written from public hardware documentation, such as [n64brew](https://n64brew.dev) for the N64, and from the ideas of existing emulators. Their code is never copied or translated line by line: we learn how the hardware works, then write our own implementation shaped for the web.

## How it works

From the ROM file to the pixels and sound in the browser, for the Nintendo 64:

```mermaid
flowchart TB
    rom[/"ROM file<br/>.z64 · .n64 · .v64"/]

    subgraph load["1 · Load"]
        parse["Rom::parse<br/>byte order, header,<br/>CIC seed, save chip"]
        boot{"IPL3<br/>encrypted?"}
        ipl3["Run the cartridge IPL3<br/>from SP DMEM"]
        resume["Copy the game code and<br/>leave the IPL3 traces"]
    end

    subgraph chips["2 · Emulated console (retro-n64)"]
        cpu["VR4300 CPU<br/>interpreter + recompiler<br/>to WebAssembly"]
        rdram[("RDRAM<br/>8 MB")]
        rsp["RSP<br/>scalar + vector unit<br/>runs the game microcode"]
        rdp["RDP<br/>rasterizer, textures,<br/>combiner, blender"]
        vi["VI<br/>framebuffer scanout"]
        ai["AI<br/>audio DMA"]
        pi["PI<br/>cartridge DMA, saves"]
        si["SI + PIF<br/>joybus"]
        pads["Controllers<br/>Controller Pak · Rumble Pak"]
    end

    subgraph web["3 · Browser (retro-web)"]
        worker["Web Worker<br/>runs one field per tick"]
        canvas["OffscreenCanvas"]
        audio["Resampler → ring buffer<br/>→ AudioWorklet"]
        idb[("IndexedDB<br/>saves and paks")]
        input["Keyboard · Gamepad<br/>shared memory"]
    end

    rom --> parse --> boot
    boot -- no --> ipl3 --> cpu
    boot -- "yes (CIC 6105)" --> resume --> cpu

    cpu <--> rdram
    cpu -- "task lists" --> rsp
    rsp <--> rdram
    rsp -- "RDP commands" --> rdp
    rdp -- "pixels" --> rdram
    rdram --> vi
    rdram --> ai
    pi -- "game data" --> rdram
    cpu <--> si <--> pads
    rom -. "cartridge bus" .-> pi

    vi -- "frame" --> worker --> canvas
    ai -- "samples" --> worker --> audio
    input --> worker --> si
    pi <-.-> idb
    pads <-.-> idb

    classDef file fill:#fef3c7,stroke:#d97706,color:#000
    classDef step fill:#e0e7ff,stroke:#4f46e5,color:#000
    classDef chip fill:#dcfce7,stroke:#16a34a,color:#000
    classDef memory fill:#fce7f3,stroke:#db2777,color:#000
    classDef browser fill:#e0f2fe,stroke:#0284c7,color:#000
    class rom file
    class parse,boot,ipl3,resume step
    class cpu,rsp,rdp,vi,ai,pi,si,pads chip
    class rdram,idb memory
    class worker,canvas,audio,input browser
```

| Step | What happens |
| --- | --- |
| Load | The ROM is normalized to big endian, its header gives the boot address, the CIC seed and the save chip. The cartridge IPL3 then runs as on the console; CIC 6105 games, whose IPL3 is encrypted with PIF code we never ship, start directly in their code with the memory state the IPL3 would have left. |
| CPU | The VR4300 executes the game. Hot code is recompiled to WebAssembly modules that the browser compiles to native code; the rest runs in the interpreter. |
| RSP | The CPU sends task lists (graphics and audio) to the RSP, which runs the game's own microcode to transform vertices and mix sound. |
| RDP | The RSP feeds commands to the RDP, which draws triangles and rectangles into the framebuffer in RDRAM. It runs on its own thread. |
| Output | Each field the VI reads the framebuffer and the AI plays a sound buffer; the worker draws the frame on the canvas and pushes the samples to the AudioWorklet, whose buffer level paces the emulation. |
| Input and saves | Buttons reach the PIF through the SI joybus. Saves and the Controller Pak are kept per game in IndexedDB; the Rumble Pak drives the gamepad vibration. |

## Crates

All crates are prefixed with `retro-`:

| Pattern | Role | Examples |
| --- | --- | --- |
| `retro-<console>` | One console, its chips as internal modules | `retro-n64`, `retro-snes` |
| `retro-cpu-<family>` | A CPU shared by several consoles | `retro-cpu-mips`, `retro-cpu-m68k` |
| `retro-sound-<chip>` | A sound chip shared by several consoles | `retro-sound-ym2612` |
| `retro-<tool>` | Shared infrastructure | `retro-core`, `retro-web`, `retro-test` |

Console identifiers: `nes`, `snes`, `n64`, `gb`, `gba`, `nds`, `sms`, `md`, `mcd`, `32x`, `saturn`, `ps1`, `psp`, `a2600`, `a7800`, `lynx`, `jaguar`, `neogeo`, `3do`.

A shared crate is only extracted once a second console needs it.

## Usage

The crates are not published on crates.io. Add one from Git:

```toml
[dependencies]
retro-n64 = { git = "https://github.com/matthieuclor/retro" }
```

```rust,no_run
use retro_n64::Rom;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("game.z64")?;
    let rom = Rom::parse(&bytes)?;

    println!("{} ({})", rom.header.title, rom.header.game_code());
    println!("{:?}, {:?}", rom.byte_order, rom.header.video_standard());

    Ok(())
}
```

No ROM, BIOS or firmware is included. Use dumps of games you own.

## Web package

`crates/retro-web/www` is the `retro-web` npm package: the WebAssembly module, its workers and a `createPlayer` entry point. Pushing a `X.Y.Z` tag builds it (or running the Release workflow by hand on an existing tag) and attaches `retro-web-<version>.tgz` to the GitHub release, which a web app installs by URL:

```json
{ "dependencies": { "retro-web": "https://github.com/matthieuclor/retro/releases/download/0.1.0/retro-web-0.1.0.tgz" } }
```

```js
import { ACCESSORIES, createPlayer, supported } from "retro-web";

const player = createPlayer({
  canvas,
  accessory: ACCESSORIES.CONTROLLER_PAK,
  onSave: (bytes) => upload("save", bytes),
  onPak: (bytes) => upload("pak", bytes),
});
await player.load(rom, { name, save, pak });
await player.stop();
```

Keys come from `keymap(bindings)`, where `bindings` maps each control of `CONTROLS` (`a`, `start`, `stickUp`, `cLeft`…) to a `KeyboardEvent.code`; `DEFAULT_BINDINGS` gives the defaults. `setKeys` and `setAccessory` change them while a game runs. A standard gamepad works without setup. Where WebGPU is available the worker renders on the GPU, otherwise it falls back to the software RDP (`gpu: false` forces it). `setScale(1 | 2 | 4 | 8 | SCALE_AUTO)` picks the resolution while a game runs; `onRenderer` lists the scales the device can hold, and in auto mode, the default, the worker raises the scale every two seconds while the emulation keeps full speed and the GPU work of a field stays under half its budget, and steps back as soon as it slows down, keeping away from that scale for 30 seconds, then twice as long after each new slowdown. Each change goes through `onScale` (for example `Auto (x4)`). The package ships its TypeScript declarations.

The page must be cross-origin isolated (`Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp`), which `supported()` checks. The player loads one ROM, sends the cartridge save and the Controller Pak whenever they change and once more on `stop()`. Bundlers must leave the package out of dependency pre-bundling so the worker and WebAssembly URLs stay relative to it (`optimizeDeps.exclude` in Vite).

## Development

```bash
cargo test --workspace
cargo cov                                    # tests + coverage, fails under 100% lines
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

To measure speed, run the bench on a ROM you own, natively or on the WebAssembly build. Both print the milliseconds per video field and a hash of the frame, which must stay identical between builds:

```bash
cargo run --release -p retro-n64 --example bench -- game.z64 900 150
bin/web && node crates/retro-web/bench.mjs game.z64 900 150
```

To check a renderer against the software RDP, record an RDP capture: it skips some fields, then stores the RDP state, the memory the RDP reads and writes, its commands and the video registers of each field. The example replays the file and reports how many fields match the live frames. Captures come from ROMs, so keep them outside the repository:

```bash
cargo run --release -p retro-n64 --example capture -- game.z64 1500 60 ~/captures/game.rdp
```

`deferred` replays captures twice, drawing each primitive at once and then through batches of render states, draws and texture loads executed at each sync point, which is what a GPU renderer receives. Both must leave the same memory:

```bash
cargo run --release -p retro-n64 --example deferred -- ~/captures/*.rdp
```

The WebGPU renderer in `crates/retro-web/www/gpu` is checked the same way. `gpu_check` runs each batch through the software RDP and writes the memory uploads, the encoded batch (draws binned per 8x8 tile, each carrying its edge setup so the shaders walk any row on their own), the memory it must leave and the texture memory. `gpu-check.mjs` runs the same batches through the WGSL shaders with [Dawn](https://github.com/dawn-gpu/node-webgpu) and compares both byte for byte. RDRAM sits on the GPU as one word per halfword, so 16 and 32-bit pixels are written without read-modify-write atomics. Texture loads run on the GPU too, in one workgroup per group of loads, and a load writes a texture memory snapshot only when a later draw reads it. Each pixel is shaded by its own invocation, which recomputes what the RDP pipeline carries from the previous pixel; the few states that feed a pixel's result into the next one run each row in order:

```bash
cargo run --release -p retro-n64 --example gpu_check -- ~/captures/gpu ~/captures/*.rdp
cd crates/retro-web && npm install && node gpu-check.mjs ~/captures/gpu/*.gpu
```

`PROFILE=1` adds the GPU time of loads, draws and ordered rows per batch. The GPU lowers its clock while the check reads results back, so `REPEAT=30` also replays each batch 30 times in a row and reports those timings, closer to a running game:

```bash
REPEAT=30 PROFILE=1 node gpu-check.mjs ~/captures/gpu/*.gpu
```

`GpuRdp` also renders at 2, 4 or 8 times the native resolution, picked with `setScale` while a game runs. The native RDRAM is still rendered and checked byte for byte, since games read their own framebuffers back. Each RDRAM halfword gets one sample per upscaled pixel in a separate buffer, where triangles are walked again at the higher resolution while fill and copy rectangles repeat their native pixel. The video interface scans the framebuffer out on the GPU too, from the native or the upscaled samples, and the check compares every field with the one the Rust video interface shows. `SCALE=4` renders the upscaled samples during the check, and `DUMP=<dir>` writes the last field of each capture as PNG files, native and upscaled:

```bash
SCALE=4 DUMP=/tmp/frames node gpu-check.mjs ~/captures/gpu/*.gpu
```

In GPU mode (`retro_set_gpu` before `retro_load`) the core records RDP batches instead of running them and hands the worker a stream after each field (`retro_stream`): packets of memory uploads, an encoded batch and the ranges it writes, then the scan of the field. RDRAM pages start trapped; the first CPU, DMA or JIT store to one marks it written, and a command that reads or writes a written page first uploads the 64-byte blocks that changed since the GPU last saw them, splitting the batch if needed. What the GPU draws comes back with `retro_write_back`, which keeps any byte the CPU wrote since. `gpu_check` also writes this stream for each capture, and `STREAM=1` plays it through the renderer and compares every field:

```bash
STREAM=1 node gpu-check.mjs ~/captures/gpu/*.gpu
```

To play in the browser, start [foreman](https://github.com/ddollar/foreman) and open <http://localhost:8000/>. It rebuilds the WebAssembly module with [watchexec](https://github.com/watchexec/watchexec) whenever a Rust file changes, optimizes it with `wasm-opt` from [Binaryen](https://github.com/WebAssembly/binaryen) and serves the page with `bin/serve`, which sends the cross-origin isolation headers that shared memory needs:

```bash
gem install foreman
brew install watchexec binaryen
foreman start -f Procfile.dev
```

`cargo cov` requires [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov).

## References

- [n64brew](https://n64brew.dev): Nintendo 64 hardware documentation
- [VR4300 User's Manual](https://n64brew.dev/wiki/File:VR4300-Users-Manual.pdf): CPU, COP0 and TLB reference
- [nemu64-test](https://github.com/thelemmy/nemu64-test) and [PeterLemon/N64](https://github.com/PeterLemon/N64): public N64 test ROMs
