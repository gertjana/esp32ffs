#![no_std]
#![no_main]

use embedded_graphics::{
    mono_font::{ascii::FONT_5X8, MonoTextStyle},
    pixelcolor::Rgb565,
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle},
    text::{Baseline, Text},
};
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_backtrace as _;
use esp_hal::{
    delay::Delay,
    dma_rx_stream_buffer,
    gpio::{Level, Output, OutputConfig},
    i2s::master::{Channels, DataFormat, I2s, TdmConfig},
    main,
    spi::{master::{Config as SpiConfig, Spi}, Mode},
    time::Rate,
};
use microfft::real::rfft_512;
use mipidsi::{
    interface::SpiInterface,
    models::ST7789,
    options::{ColorInversion, Orientation, Rotation},
    Builder,
};

esp_bootloader_esp_idf::esp_app_desc!();

const N: usize = 512;
const SAMPLE_RATE: u32 = 16_000;
const BARS: usize = 40;
const BAR_W: i32 = 8;
const BASE_Y: i32 = 159; // bars grow upwards from here, labels sit below
const MAX_H: i32 = 155;

// log2 of FFT magnitude mapped onto 0..MAX_H; the top follows the loudest recent peak
const LOG_LO: f32 = 11.0;
const MIN_RANGE: f32 = 10.0;
const AVG_FRAMES: u32 = 6; // spectra averaged per display update (~0.1 s each)
const AGC_DECAY: f32 = 0.01 * AVG_FRAMES as f32; // log2 steps per update (~0.6 per second)
const FALL: i32 = 10; // pixels a bar drops per update

fn fast_log2(x: f32) -> f32 {
    x.to_bits() as f32 * (1.0 / (1u32 << 23) as f32) - 127.0
}

fn bar_color(i: usize) -> Rgb565 {
    let t = (i * 31 / (BARS - 1)) as u8;
    Rgb565::new(t, 63 - t * 2, 31 - t)
}

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());
    let mut delay = Delay::new();

    // ---- Display: ST7789 320x240 on SPI2 ----
    let spi = Spi::new(
        p.SPI2,
        SpiConfig::default()
            .with_frequency(Rate::from_mhz(40))
            .with_mode(Mode::_0),
    )
    .unwrap()
    .with_sck(p.GPIO19) // D8
    .with_mosi(p.GPIO18); // D10
    let cs = Output::new(p.GPIO21, Level::High, OutputConfig::default()); // D3
    let dc = Output::new(p.GPIO22, Level::Low, OutputConfig::default()); // D4
    let rst = Output::new(p.GPIO23, Level::High, OutputConfig::default()); // D5
    let spi_dev = ExclusiveDevice::new_no_delay(spi, cs).unwrap();

    let mut di_buf = [0u8; 512];
    let di = SpiInterface::new(spi_dev, dc, &mut di_buf);
    let mut display = Builder::new(ST7789, di)
        .display_size(170, 320)
        .display_offset(35, 0)
        .invert_colors(ColorInversion::Inverted)
        .orientation(Orientation::new().rotate(Rotation::Deg90))
        .reset_pin(rst)
        .init(&mut delay)
        .unwrap();
    display.clear(Rgb565::BLACK).unwrap();

    // ---- Microphone: INMP441 on I2S0 ----
    let rx_buffer = dma_rx_stream_buffer!(8192, 1024);
    let i2s = I2s::new(
        p.I2S0,
        p.DMA_CH0,
        TdmConfig::new_tdm_philips()
            .with_sample_rate(Rate::from_hz(SAMPLE_RATE))
            .with_data_format(DataFormat::Data32Channel16)
            .with_channels(Channels::new(2, 0b10, None)), // INMP441 data arrives in the second (right) slot
    )
    .unwrap();
    let i2s_rx = i2s
        .i2s_rx
        .with_bclk(p.GPIO0) // D0
        .with_ws(p.GPIO1) // D1
        .with_din(p.GPIO2) // D2
        .build();
    let mut transfer = i2s_rx.read(rx_buffer).unwrap_or_else(|_| panic!("i2s read"));

    // Log-spaced bin edges over FFT bins 1..=256
    let mut edges = [0usize; BARS + 1];
    let ratio = 1.1485f32; // 256^(1/40)
    let mut e = 1.0f32;
    edges[0] = 1;
    for i in 1..=BARS {
        e *= ratio;
        edges[i] = (e as usize).max(edges[i - 1] + 1).min(257);
    }

    // Frequency labels under the bars
    let label_style = MonoTextStyle::new(&FONT_5X8, Rgb565::WHITE);
    let labels: [(u32, &str); 7] = [
        (100, "100"),
        (250, "250"),
        (500, "500"),
        (1000, "1k"),
        (2000, "2k"),
        (4000, "4k"),
        (7500, "7.5k"),
    ];
    let axis = Rgb565::new(16, 32, 16);
    Rectangle::new(Point::new(0, BASE_Y + 1), Size::new(BARS as u32 * BAR_W as u32, 1))
        .into_styled(PrimitiveStyle::with_fill(axis))
        .draw(&mut display)
        .unwrap();
    for (hz, text) in labels {
        let bin = (hz * N as u32 / SAMPLE_RATE) as usize;
        let bar = (0..BARS).rev().find(|&b| edges[b] <= bin).unwrap_or(0);
        let w = text.len() as i32 * 5;
        let x = (bar as i32 * BAR_W).min(BARS as i32 * BAR_W - w);
        Rectangle::new(Point::new(bar as i32 * BAR_W + BAR_W / 2 - 1, BASE_Y + 1), Size::new(1, 3))
            .into_styled(PrimitiveStyle::with_fill(axis))
            .draw(&mut display)
            .unwrap();
        Text::with_baseline(text, Point::new(x, BASE_Y + 4), label_style, Baseline::Top)
            .draw(&mut display)
            .unwrap();
    }

    let mut ring = [0i16; N];
    let mut head = 0usize;
    let mut fresh = 0usize;
    let mut bytes = [0u8; 1024];
    let mut frame = [0f32; N];
    let mut heights = [0i32; BARS];
    let mut acc = [0f32; BARS];
    let mut acc_n = 0u32;
    let mut top = LOG_LO + MIN_RANGE;

    loop {
        // Drain whatever the DMA has produced into the ring buffer
        loop {
            let avail = transfer.available_bytes();
            if avail < 2 {
                break;
            }
            let n = transfer.pop(&mut bytes[..avail.min(1024) & !1]);
            for c in bytes[..n].chunks_exact(2) {
                ring[head] = i16::from_le_bytes([c[0], c[1]]);
                head = (head + 1) % N;
                fresh += 1;
            }
        }
        if fresh < N / 2 {
            continue;
        }
        fresh = 0;

        // Oldest-first, DC removed, Welch window (parabola, no sin needed)
        let mut sum = 0i32;
        for s in ring.iter() {
            sum += *s as i32;
        }
        let mean = (sum / N as i32) as f32;
        for i in 0..N {
            let s = ring[(head + i) % N] as f32 - mean;
            let x = i as f32 / N as f32;
            frame[i] = s * 4.0 * x * (1.0 - x);
        }

        let spec = rfft_512(&mut frame);
        spec[0].im = 0.0;

        let mut frame_max = LOG_LO;
        for b in 0..BARS {
            let mut peak = 1.0f32;
            for k in edges[b]..edges[b + 1].min(256) {
                let (a, c) = (spec[k].re.abs(), spec[k].im.abs());
                let m = a.max(c) + 0.5 * a.min(c);
                peak = peak.max(m);
            }
            acc[b] += peak;
        }
        acc_n += 1;
        if acc_n < AVG_FRAMES {
            continue;
        }
        let mut logs = [0f32; BARS];
        for b in 0..BARS {
            logs[b] = fast_log2(acc[b] / acc_n as f32);
            frame_max = frame_max.max(logs[b]);
            acc[b] = 0.0;
        }
        acc_n = 0;
        top = (top - AGC_DECAY).max(frame_max).max(LOG_LO + MIN_RANGE);

        for b in 0..BARS {
            let t = ((logs[b] - LOG_LO) / (top - LOG_LO)).clamp(0.0, 1.0);
            let target = (t * MAX_H as f32) as i32;
            let old = heights[b];
            // fast attack, slow decay
            let new = if target > old { target } else { (old - FALL).max(target) };
            heights[b] = new;
            if new == old {
                continue;
            }
            let x = b as i32 * BAR_W;
            let (y0, h, color) = if new > old {
                (BASE_Y - new, new - old, bar_color(b))
            } else {
                (BASE_Y - old, old - new, Rgb565::BLACK)
            };
            Rectangle::new(Point::new(x, y0), Size::new((BAR_W - 1) as u32, h as u32))
                .into_styled(PrimitiveStyle::with_fill(color))
                .draw(&mut display)
                .unwrap();
        }
    }
}
