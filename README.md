# esp32ffs

Audio spectrum analyzer for the Seeed XIAO ESP32-C6. An INMP441 I2S microphone is sampled at 16 kHz, run through a 512-point FFT and drawn as 40 bars on a 1.9" ST7789 (170x320) display. Written in Rust (`no_std`, esp-hal).

## Hardware

- Seeed XIAO ESP32-C6
- INMP441 I2S MEMS microphone
- Comphic 1.9" ST7789 170x320 SPI display (500810871)
- A carrier PCB that holds all three: the KiCad project, assembly notes and pin map are in [hardware/](hardware/README.md)

## Build and flash

You need Rust installed through [rustup](https://rustup.rs) and [espflash](https://github.com/esp-rs/espflash) (`cargo install espflash`). `rust-toolchain.toml` selects the stable toolchain and the `riscv32imac-unknown-none-elf` target, and rustup installs them on first use.

With the board connected over USB:

```sh
cargo run --release
```

This builds, flashes and opens the serial monitor (the runner is set in `.cargo/config.toml`).

## How it works

- I2S DMA fills a 512-sample ring buffer, and a new spectrum is computed every 256 samples (16 ms).
- Each frame has its DC offset removed, gets a Welch window and goes through `microfft`'s real FFT.
- The bins from 31 Hz to 8 kHz are grouped into 40 log-spaced bars, and 6 spectra are averaged per screen update.
- The scale adapts automatically: the top follows the loudest recent peak and decays slowly. Bars rise instantly and fall 10 px per update.
