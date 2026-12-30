<div align="center">
  <img width="200" height="200" src="crates/conrod-ui/icons/conrod.png" alt="Conrod app icon">
</div>

<div align="center">
  <h1><b>Conrod</b></h1>
  <p><i>Conrod scans RAW and JPEG folders to find vehicles and people, cull frames, and write keywords to XMP sidecars.</i></p>
</div>

<h6 align="center">
  <a href="https://github.com/24th-Frame-Media/conrod/releases">Releases</a> &nbsp;|&nbsp; <a href="docs/wiki/Home.md">Wiki</a> &nbsp;|&nbsp; <a href="LICENSE">License</a>
</h6>

<div align="center">
  <a href="docs/images/screenshots/review.webp"><img src="docs/images/screenshots/review.webp" width="272" alt="Review: a race album with the suggested keepers starred"></a>
  <a href="docs/images/screenshots/scan.webp"><img src="docs/images/screenshots/scan.webp" width="272" alt="Scan: photos as they are read, and what each step finds"></a>
  <a href="docs/images/screenshots/library.webp"><img src="docs/images/screenshots/library.webp" width="272" alt="Library: a race weekend as separate albums"></a>
  <br>
  <sub>Review, Scan and Library. Click a picture to open it full size.</sub>
</div>

---

> **2.0 is being tested.** This page and the guides describe 2.0, which is out as a [beta](https://github.com/24th-Frame-Media/conrod/releases). The current version is 1.0.7, and [its guide is here](https://github.com/24th-Frame-Media/conrod/blob/v1.0.7/docs/wiki/Home.md).

## Installation

Conrod is a native app for Linux and Windows, built with Rust and Slint. Both get every release, and Linux is where it is developed and tested the most. A Mac version is coming soon. The legacy Python release lives on the [`legacy-python`](https://github.com/24th-Frame-Media/conrod/tree/legacy-python) branch.

### Linux

| Package | For | How |
|:---|:---|:---|
| **Flatpak** | Any distribution, recommended | See below. Updates arrive with `flatpak update`. |
| **NixOS** | NixOS and Nix | The flake has a package and a module: [`packaging/nixos`](packaging/nixos/README.md). |
| **Arch** | Arch and its relatives | `makepkg -si` with the [`PKGBUILD`](packaging/arch/conrod-bin/PKGBUILD). |
| **Tarball** | Other recent distributions | Unpack `conrod-<v>-x86_64-linux.tar.zst` from [Releases](https://github.com/24th-Frame-Media/conrod/releases) and run `bin/Conrod`. |

Add the Flatpak repo once, then install Conrod from it:

```sh
flatpak remote-add --user --if-not-exists kapsikkum-apps https://kapsikkum.github.io/apps/flatpak/kapsikkum-apps.flatpakrepo
flatpak install --user kapsikkum-apps com.kapsikkum.Conrod
flatpak run com.kapsikkum.Conrod
```

Each release also carries the bundle (`Conrod-<v>-x86_64.flatpak`) for an offline install with `flatpak install --user Conrod-<v>-x86_64.flatpak`.

- **Graphics card:** the Flatpak uses `/dev/dri` and Vulkan. AMD and Intel work through the Mesa drivers Flatpak ships; NVIDIA needs the matching `org.freedesktop.Platform.GL.nvidia-*` extension, which `flatpak update` installs to match your driver.
- **Folders:** Conrod can read and write your home folder, Pictures, `/mnt`, `/media` and `/run/media` (cards and network shares), because it writes ratings and keywords into your files. To narrow it, for example: `flatpak override --user --nofilesystem=/mnt com.kapsikkum.Conrod`.
- **Your library:** the database, settings and models live in `~/.conrod`, the same folder a native install uses. If you remove home access with an override, they move to `~/.var/app/com.kapsikkum.Conrod/.conrod`.

### Windows

Download from [Releases](https://github.com/24th-Frame-Media/conrod/releases):

| Build | File | Notes |
|:---|:---|:---|
| **Installer** | `Conrod-<v>-win64-setup.exe` | Per-user installation, no admin rights required. |
| **Portable** | `Conrod-<v>-win64.zip` | Unzip and launch `Conrod.exe`. |

*Note: Builds are not code-signed; Windows SmartScreen will ask for confirmation on first launch.*

---

## Requirements

- **Linux, or Windows 10 or 11, 64-bit.** The window is native; no browser runtime is needed.
- The detector, plate reader, OCR, Roundel race-number reader, face, grouping models, and ExifTool ship with the app or download on first run. The start-up splash shows each step.
- **Graphics card (optional)**: detection can run on a graphics card, through Vulkan on Linux and DirectML on Windows. Without one, detection runs on the processor.
- **Optional AI**: make/model/colour needs a vision model. Use a local [Ollama](https://ollama.com/) server (`ollama pull qwen3-vl:8b-instruct-q4_K_M`), or add an OpenRouter or OpenCode credits key in **Settings > AI models**. Conrod's built-in Spotter reads vehicles, and its built-in Conrod Decider (or JEV through OpenCode credits) judges moments.
- **Other photo programs (optional)**: Conrod writes stars, picks and colour labels straight into your files by default, so [Greycard](https://greycard.org), Lightroom and others see them without anything else installed. Conrod opens albums in Greycard. An optional plug-in, **Conrod in Lightroom**, brings them into a Lightroom Classic catalog.
- **Existing Users**: libraries in `~/.conrod`, on Windows `%USERPROFILE%\.conrod` (settings, models and your albums) open automatically. If you try a 2.0 beta, copy that folder first and keep the copy somewhere safe. On Windows, beta 2 cannot update itself. Install beta 4 once by hand from the setup file on the releases page. Your library, settings and entry list stay.
- See [`docs/user/ai-models.md`](docs/user/ai-models.md) for model choices, prices, and setup, and [`docs/wiki/`](docs/wiki/Home.md) for photographer-facing guides.

---

## Features & Guides

Step-by-step guides live in the [wiki](docs/wiki/Home.md). Each feature links to the page that walks through it.

### [Getting started](docs/wiki/Getting-started.md)
1. Install Conrod and launch it. The splash opens the library, checks models and ExifTool, and reads the graphics card.
2. On first run, answer the setup wizard: the shoot types you photograph, how strict the blur check should be, and who is in your pictures.
3. Press **Import photos**, choose the folder, pick the shoot type, and start.
4. When the scan finishes, Review opens on the suggested keepers. Rate, edit detections, then **Export** to put stars, labels and keywords into the files.

### [Albums and scanning](docs/wiki/Albums-and-scanning.md)
Start several albums; one scans at a time and the rest wait their turn. **Remove from queue** takes a waiting album out again, and the running one can be paused, resumed and stopped.

### [How culling works](docs/wiki/How-culling-works.md)
- **Non-destructive**: RAW files stay as they are, unless you choose to embed, which only ever writes into Canon ones; metadata is written to `.xmp` sidecars for Greycard, Lightroom, Photo Mechanic, Bridge, and Capture One. JPEGs update in place.
- **Sharpness scoring**: subject-level focus scoring distinguishes a soft frame from a sharp car against a streaked pan. Composition, moments, and burst suggestions never demote a sharp frame.
- **AF-aware subject**: the car under the camera's autofocus area is the main subject, on [the cameras whose focus point Conrod reads](docs/af-support.md); other cars in the frame are background and are dimmed in Review. Without usable AF data, the sharpest car is the subject.
- **Bursts and moments**: per-camera time bursts, optional look-alike merging, and a suggested keeper per stack. Moments (tyre smoke, an overtake, the top of a jump) affect ranking only within a sharpness band.
- **Formats**: Canon (`.cr3`, `.cr2`), Nikon (`.nef`), Sony (`.arw`), Fujifilm (`.raf`), Olympus and OM System (`.orf`), Panasonic (`.rw2`), Leica (`.rwl`), Pentax (`.pef`) and Samsung (`.srw`) RAW, and JPEG (`.jpg`, `.jpeg`). [Which cameras were tested](docs/raw-support.md). DNG is not read yet.

### [Identify](docs/wiki/Identify.md)
Race numbers, plates, make/model/colour/team, sponsor livery, and names. Works with local Ollama, OpenRouter, or OpenCode Go, and still reads plates and numbers with the vision model off. Roundel (race numbers) is the race-number reader in the 2.0 beta. PP-OCR (older) stays as a choice in Settings. **Entry List Matching**: drop in an event entry CSV (`number,driver,team,...`) so keywords carry the right driver and team (see [`samples/entries-example.csv`](samples/entries-example.csv)). With an entry list, a confident listed number can fill car, team and drivers from the list without asking the vision model.

### [Lightroom integration](docs/wiki/Lightroom-integration.md)
Stars, picks, and colour labels written to your files; an optional plug-in applies them in Lightroom. The everyday path is three presses: **Cull in Conrod** in Lightroom, **Start** in Conrod, then **Get results** in Lightroom. Conrod can read flags from the plug-in or a `.lrcat` catalog. Presets from Lightroom, Greycard and darktable can be brought into Conrod's own library and applied to your picks. Greycard can also use Lightroom presets. Greycard converts them, so the look can differ from Lightroom. See [hand-over](docs/guide/hand-over.md#presets).

### [Settings reference](docs/wiki/Settings-reference.md) · [Recommended setups](docs/wiki/Recommended-setups.md) · [Troubleshooting](docs/wiki/Troubleshooting.md) · [Roadmap](docs/wiki/Roadmap.md)
Shoot defaults, AI models, identification, Lightroom, storage, and the vehicle registry all live in **Settings**.

### Screens
- **Library**: every album, its progress, its place in the line, and **Import photos**.
- **Scan**: the photos as they are read, with what each step finds in them, how far it is and how long it still takes.
- **Review**: the cull with stacks, keepers, sharpness results, detections, moments, identification, and the export into your files.
- **Settings**: shoot defaults, AI models, identification, Lightroom, storage, and the vehicle registry.

---

## Models

| Task | Model | Purpose |
|---|---|---|
| Vehicles | YOLO26m (DirectML / GPU) | Every car in our hardest 40-frame test set (40/40, up from 36/40); ~30% slower than YOLO11s |
| Plates | open-image-models | License plates & number roundels |
| Plate text | fast-plate-ocr | Dedicated plate character recognition |
| Livery & numbers | Roundel (race numbers), or PP-OCR (older) | For competition numbers. PP-OCR (older) also reads sponsor decals and livery text. Roundel leaves a number blank when not sure enough. With an entry list, Roundel chooses only listed numbers. |
| Burst groups | DINOv2 (quantized) | Visual similarity clustering |
| Moments | Decision model: Conrod Decider or OpenCode JEV | Tyre smoke, an overtake, the top of a jump; same sharpness-band tie-break either way. The built-in Spotter reads vehicles, not moments: without a moments model only its populated action tags can be shown, and a frame with no tag reads as judged with no moment. |
| Make/model/livery | Qwen3-VL 8B (Ollama), or a cloud vision model (OpenCode credits / OpenRouter) | Vehicle visual identification |

Best free: **qwen3-vl:8b** on your own PC.  
Best paid value: **gpt-6-luna** at about **$0.42 per 1,000 cars**.  
[See all 10 models](#benchmark-details).

### Overriding the default models (developer)

The built-in spotter and decision models have hardcoded defaults. A developer
testing a new GGUF or prompt can override them without rebuilding. Ordinary
users never need this; a wrong file can break output parsing.

Each field is optional and an empty field means "use the default". Resolution
order per field is **saved setting → environment → hardcoded default**. A
setting that is present but unreadable falls back to the default with a warning
(shown under System → Developer options); it does not fall through to the
environment. A model value may be an absolute path or a file name already known
to `scripts/assets.json` / present in the model folders.

| Slot | Setting | Environment |
|---|---|---|
| Spotter weights | `vlm_override_model` | `CONROD_VLM_MODEL` |
| Spotter projector | `vlm_override_mmproj` | `CONROD_VLM_MMPROJ` |
| Spotter prompt file | `vlm_override_prompt` | `CONROD_VLM_PROMPT` |
| Spotter display name | `vlm_override_name` | `CONROD_VLM_NAME` |
| Decider weights | `decider_override_model` | `CONROD_DECIDER_MODEL` |
| Decider projector | `decider_override_mmproj` | `CONROD_DECIDER_MMPROJ` |
| Decider display name | `decider_override_name` | `CONROD_DECIDER_NAME` |

The decider override needs both its weights and projector; with only one set it
is ignored and the default quant runs. `CONROD_VLM_PROMPT` points at a text
file: it replaces the built-in prompt verbatim, and the request asks for a plain
JSON object rather than the v3 constrained schema, so v4 fields such as
`description` are accepted. An overridden decider reads its calibration
temperature from the GGUF metadata when present, otherwise a neutral `1.0`.

Edit the fields in **Settings → Advanced → Developer** and press Save
changes; the running server is unloaded so the next Identify starts the new
model. To revert one slot, use its **Reset to default** button.

---

## Benchmark

<details id="benchmark-details">
<summary>Benchmark details (22 Nov 2026, 3 frames, 10 models)</summary>

<table>
<tr>
<td><img src="docs/images/benchmark_gemini.jpg" width="200" alt="Blue Holden Gemini, door 366"><br>Blue Holden Gemini · door 366</td>
<td><img src="docs/images/benchmark_mustang.jpg" width="200" alt="Black and green Ford Mustang, door 43"><br>Black and green Ford Mustang · door 43</td>
<td><img src="docs/images/benchmark_datsun.jpg" width="200" alt="Orange Datsun 240Z, door 374"><br>Orange Datsun 240Z · door 374</td>
</tr>
</table>

| Model | What it is | Where it runs | Cars right | Numbers right | Sponsors found | Speed | Cost per 1,000 cars | Verdict |
|---|---|---|---|---|---|---|---|---|
| qwen3-vl:8b-instruct-q4_K_M | Small open vision model (8B) | Your own PC | 2/3 | 3/3 | 11/16 | about 9 s | $0 (own hardware) | Winner |
| glm-5.3-flash | Fast cloud model (current default) | Cloud | 2/3 | 3/3 | 8/16 | about 6 s, one 52 s | $1.73 | Baseline |
| gpt-6-luna | Cheap general-purpose GPT | Cloud | 2/3 | 3/3 | 8/16 | about 8 s | $0.42 | Value |
| minimax-m3.1-flash* | Cheapest very fast model | Cloud | 2/3 | 3/3 | 5/16 | about 2 s | $0.41 | Unreliable |
| claude-haiku-5-5 | Small Claude | Cloud | 1/3 | 3/3 | 7/16 | about 4 s | $0.38 | Solid |
| gemini-3.5-flash-lite | Cheapest Gemini | Cloud | 2/3 | 3/3 | 12/16 | about 22 s, frequent retries | $0.88 | Bursty |
| qwen2.5vl:7b | Older open vision model (7B) | Your own PC | 1/3 | 3/3 | 9/16 | about 5 s | $0 (own hardware) | Aging |
| deepseek-v4.1-flash | Reasoning model | Cloud | 2/3 | 2/3 | 6/16 | about 59 s | $3.59 | Overkill |
| strata/qwen3.8-flash-next-coder-iq1_m | Self-hosted model | Your own PC (self-hosted) | 1/3 | 3/3 | 7/16 | about 92 s | $0 (self-hosted) | Slow |
| mimo-iq4:latest | Small open model (4-bit) | Your own PC | 0/3 | 1/3 | 3/16 | about 15 s | $0 (own hardware) | Avoid |

\* `minimax-m3.1-flash` was unavailable upstream; the row is its sibling `minimax-m3`.

Cars right = make and model both correct. Numbers right = door number exact.
Sponsors found = out of 16 across the three cars. Local rows use the reader's own GPU;
cloud rows are one provider's pay-as-you-go list rate, one image per car.
</details>

<details><summary>Other reader models we tried (Nov 2026)</summary>

Nothing in the small class can name a car — the free local qwen3-vl:8b keeps the job.

| Model | Where | Cars | Numbers | Sponsors | Note |
|---|---|---|---|---|---|
| qwen3-vl:8b (local) | Your PC | 2/3 | 3/3 | 10/16 | Winner, free |
| qwen3.8-flash | Cloud (credits) | 2/3 | 3/3 | 8/16 | Same numbers as the winner, $0.87 per 1,000 cars |
| qwen3-vl:4b | Your PC | 0/3 | 2/3 | 10/16 | Refuses to name cars |
| qwen3-vl:2b | Your PC | 0/3 | 0/3 | 8/16 | Cannot answer in the required format |
| gemma4:e4b | Your PC | 0/3 | 3/3 | 7/16 | Calls the Datsun a 240Z |
| gemma3:4b | Your PC | 0/3 | 3/3 | 6/16 | — |
| minicpm-v:8b | Your PC | 0/3 | 0/3 | 3/16 | Fails the answer format |
| granite3.2-vision:2b | Your PC | 0/3 | 2/3 | 0/16 | — |
| moondream | Your PC | 0/3 | 1/3 | 0/16 | — |
| openclaw-qwen3vl-8b finetune | Your PC | 1/3 | 2/3 | 3/16 | Slower and worse than its base model |

23 Nov 2026, 3 Challenge Bathurst frames, one crop per car.
</details>

<details><summary>Car-finder upgrade (Nov 2026)</summary>

YOLO26m found every car in the hardest 40-frame set; it replaces YOLO11s as the default.

| Model | Hard frames found | Confidence on the hardest | Speed vs old | Note |
|---|---|---|---|---|
| yolo11s (old) | 36/40 | 0.38 | — | Kept as a fallback |
| yolo11m | 37/40 | 0.67 | +30% | — |
| yolo11l | 39/40 | 0.58 | +50% | — |
| yolo26m | 40/40 | 0.85 | +30% | New default |
| yolo26l | 40/40 | 0.85 | +60% | No gain over yolo26m |

23 Nov 2026, 40 hardest frames from a real album: cars the finder missed, low-confidence finds, and tiny distant cars.
</details>

---

## Building

Prerequisites: Rust (MSVC) and the C++ Build Tools. There is no Node, no
frontend build and no WebView2: the window is native Slint, compiled into
the one binary.

```powershell
# Run the app (add --mock for the built-in demo library)
cargo run -p conrod-ui

# Run tests and lints
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Compile the release installer (cargo-packager; see crates/conrod-ui/Cargo.toml)
cargo build -p conrod-ui --release
cargo packager --release -f nsis
```

Output installer: `target/release/Conrod_<version>_x64-setup.exe`.

### Building on Linux (NixOS)

Linux builds from the same tree. Everything is project-local: the flake's dev
shell (`nix develop`) supplies the Rust toolchain (including the
`x86_64-pc-windows-msvc` target for `cargo xwin check`), the X/Wayland
libraries Slint links, ExifTool, bsdtar and the Vulkan loader; nothing is
installed system-wide. There is no Node in the shell.

```sh
nix develop                                   # sets VK_DRIVER_FILES (RADV) and LD_LIBRARY_PATH
export CARGO_TARGET_DIR=$HOME/build/conrod-target CARGO_BUILD_JOBS=6   # keep it out of the checkout
cargo build --release -p conrod-cli          # CLI: selftest | cull <folder> | install-models
cargo build --release -p conrod-ui           # the Slint app, binary: $CARGO_TARGET_DIR/release/Conrod
cargo test --release --workspace
```

For a headless smoke test: `xvfb-run -a Conrod`.

**Execution providers.** `ort`'s DirectML feature is Windows-only (`cfg(windows)` in `conrod-vision`). On Linux the detector, plate, OCR, faces, similarity and taste models run on ONNX Runtime's **WebGPU** provider (Dawn over Vulkan, so any Vulkan GPU, no ROCm or CUDA), falling back to the CPU provider when WebGPU will not take a model or no Vulkan device exists; the status area says `WebGPU` or `CPU`. On an RX 6700 XT the YOLO26m detector runs 3000x2000 frames at about 17 fps against 1.2 fps on the Ryzen 7 2700X's CPU provider (`cargo run --release -p conrod-vision --example epbench -- <model.onnx> cpu|gpu [runs]`). The prebuilt ONNX Runtime comes with `libwebgpu_dawn.so`, a dynamic dependency: the binaries carry an `$ORIGIN` / `$ORIGIN/../lib/conrod` rpath, and a bare `cargo run` of an example needs `LD_LIBRARY_PATH=$CARGO_TARGET_DIR/release`.

**Where things live** (`CONROD_HOME`, default `~/.conrod`, same as Windows):

| What | Where |
| --- | --- |
| ONNX models (`yolo26m-960.onnx`, plates, OCR, DINOv2, YuNet) | `~/.conrod/models/`; `conrod-cli install-models` (or Settings) downloads them, including `yolo26m-960.onnx` from the `assets-v1` release |
| Decision model, Conrod Decider: `conrod-decider-2b-v4-q8_0.gguf` + `mmproj-conrod-decider-2b-v4-f16.gguf` | `~/.conrod/models/`; the only local decision model (the old `decider_quant` setting is ignored) |
| Spotter VLM: `conrod-spotter-2b-v4-q8_0.gguf` + `mmproj-conrod-spotter-2b-v4-f16.gguf` | `~/.conrod/models/`; the built-in vision server runs it instead of Qwen3-VL-8B whenever both files exist |
| llama.cpp runtime (`libllama.so`, `libmtmd.so`, `libggml*.so`, `libggml-vulkan.so`, `llama-server`) | `~/.conrod/tools/decider-runtime/` |

The Linux manifest entry downloads the official llama.cpp b12359 Ubuntu Vulkan build (`llama-b12359-bin-ubuntu-vulkan-x64.tar.gz`) into that folder, and ExifTool's Perl tarball when neither a bundled copy nor `exiftool` on `PATH` exists. Those are generic glibc binaries: they do not run on NixOS, where the Nix package (below) bundles a patched runtime and the download is skipped. To use your own build, point `CONROD_RUNTIME_DIR` at a folder with `libllama.so`, `libmtmd.so`, `libggml*.so`, `libggml-vulkan.so` and `llama-server`. The `.so` files must find `libvulkan.so.1` and `VK_DRIVER_FILES` should name the RADV ICD (`/run/opengl-driver/share/vulkan/icd.d/radeon_icd.x86_64.json`) so lavapipe is never chosen.

**Runtime discovery.** The llama.cpp runtime, ExifTool and the archive tool are looked for in this order, first hit wins:

1. the environment: `CONROD_RUNTIME_DIR` (a folder), `CONROD_EXIFTOOL` (the executable), `CONROD_BSDTAR` (the executable);
2. a bundled copy: `../lib/conrod` relative to the executable (`lib/conrod/exiftool/` for ExifTool), `/app/lib/conrod` (Flatpak), `resources/` beside the executable;
3. `~/.conrod/tools` (what the app downloaded: `decider-runtime/`, `exiftool/`);
4. `PATH`: `exiftool`; `bsdtar`, then `tar` (GNU `tar` reads the Linux `.tar.gz` assets, not zips).

Models are looked for in `CONROD_MODELS_DIR`, `~/.conrod/models` (what you downloaded or placed there wins), then the bundled `models/` folders (`../lib/conrod/models`, `/app/lib/conrod/models`, `resources/models`).

**Hugging Face token.** Both models, `kapsikkum/conrod-spotter-2b` and `kapsikkum/conrod-decider-2b`, are public and Apache-2.0, so they download without a token. The downloader sends `Authorization: Bearer <token>` to `huggingface.co` (and nowhere else) when `HF_TOKEN` is set or `~/.cache/huggingface/token` exists (`huggingface-cli login` writes it; `HF_HOME` is honoured). Place the files by hand in `~/.conrod/models/` if you prefer.

**VRAM** is read from amdgpu sysfs (`/sys/class/drm/card*/device/mem_info_vram_{total,used}`), falling back to `nvidia-smi`. Measured on an RX 6700 XT (12 GB), whole process, 1.6 MP requests: Conrod Decider 3.96 GiB, spotter 3.36 GiB; the spotter and the decider resident together peak at 9.0 GiB including the ~1.7 GiB the desktop already holds.

**Known gaps.** The child-process kill-on-close guarantee is a job object on Windows; on Linux `llama-server` gets `PR_SET_PDEATHSIG(SIGTERM)` (set from one long-lived thread, since the kernel ties the signal to the spawning thread) plus the pid-file sweep. There is no NSIS installer on Linux; see "Linux packages" for the tarball, Arch, Flatpak and Nix.

### Linux packages

`scripts/package-linux.sh` (run it as `nix develop --command bash scripts/package-linux.sh`) builds the release binaries and assembles `dist/conrod-<version>-x86_64-linux.tar.zst`: `bin/{Conrod,conrod-cli}` with `$ORIGIN`-relative rpaths and the standard glibc loader, `lib/conrod/` (llama.cpp Vulkan runtime and `llama-server`, `libwebgpu_dawn.so`, the pinned ONNX models), `share/applications/conrod.desktop`, `share/icons`, licences. glibc, the X/Wayland libraries Slint needs and the Vulkan loader come from the distro; the build host's glibc sets the minimum (binaries built on this NixOS host need glibc 2.43).

- **Tarball:** unpack anywhere and run `bin/Conrod`. Install ExifTool (`perl-image-exiftool`, `libimage-exiftool-perl`) or let the app fetch it.
- **Arch:** `packaging/arch/conrod-bin/PKGBUILD` (+ `.SRCINFO`) installs the tarball to `/opt/conrod` with `/usr/bin/conrod` and `/usr/bin/conrod-cli` symlinks, the desktop file and icons. Put the tarball next to the PKGBUILD and run `makepkg -si`.
- **Flatpak:** `packaging/flatpak/build.sh` builds `dist/Conrod-<version>-x86_64.flatpak` (app id `com.kapsikkum.Conrod`, branch `stable`, GNOME 51 runtime) and the tarball from one compile: it runs `cargo build` inside `org.gnome.Sdk//51` with the `rust-stable` extension, so the binaries link the runtime's own glibc (2.44) and X/Wayland libraries, stages them with `scripts/package-linux.sh`, then packages that tree with `packaging/flatpak/com.kapsikkum.Conrod.yml` (Perl and ExifTool are built as modules). Access: network, Wayland/X11, `/dev/dri`, home, Pictures, `/mnt`, `/media`, `/run/media`. The release workflow runs the same script and self-tests the installed bundle. There is no tray icon in the Flatpak (the GNOME runtime has no libayatana-appindicator), so closing the window quits.
- **Nix:** `flake.nix` exposes `packages.x86_64-linux.{conrod,default}` and `nixosModules.default` (`programs.conrod.enable`). `nix/package.nix` builds the Slint app and the CLI from source with a fixed-output fetch for ONNX Runtime and bundles the pinned llama.cpp runtime; no Node, no frontend build. See `packaging/nixos/README.md` for the snippet to add to a NixOS flake and a `modules/programs/conrod/default.nix` draft.

### Dev mode

`Conrod.exe --dev` (or `CONROD_DEV=1`) starts an isolated development instance: it uses `~/.conrod-dev` instead of `~/.conrod` (settings, database, models, cache and the Lightroom bridge — an explicit `CONROD_HOME` still wins, so a release session never shares a database with it). Dev mode is unmistakable: the window reads **Conrod [DEV]**, the title bar carries the amber hairline and the dev slot naming the isolated data home, and the splash and Settings name it too.

There is no dev server and no frontend to rebuild: run `cargo run -p conrod-ui -- --dev` (or set `CONROD_DEV=1`). Editing a `.slint` file just means rebuilding, as with any Rust change.

See [`API.md`](API.md) for the internal command API and [`RELEASING.md`](RELEASING.md) for release workflows.

---

## License

Conrod is licensed under **AGPL-3.0-or-later**. See [`LICENSE`](LICENSE) for the full text and [`NOTICE`](NOTICE) for the project grant.

Third-party components have their own terms. Detection uses Ultralytics YOLO (AGPL-3.0). Plate detection is MIT. [`scripts/assets.json`](scripts/assets.json) lists licence identifiers and hashes for downloadable models and runtimes. Packaged builds include `THIRD-PARTY-NOTICES.txt`, generated from the locked Rust dependency metadata and checked-in notices for ONNX Runtime, ExifTool and Perl. Crates whose published source ships no licence file are listed explicitly under Uncovered; Linux lists `libseat` and `libseat-sys` (their manifests declare MIT, but their sources carry no licence text). Runtime licences for downloadable models remain listed in `scripts/assets.json`.
