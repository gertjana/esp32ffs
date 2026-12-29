# Spectrum carrier PCB

29 x 62 mm, 2-layer, same outline and 4x 2.2 mm mounting holes (2 mm from edges) as the
Comphic 1.9" ST7789 170x320 module (500810871). It sits behind the display.

- J1: the display's 8-pin header (GND VCC SCL SDA RES DC CS BLK) goes through J1. Pin tails must be trimmed
  flush on the XIAO side (the gap to the display PCB is only ~2.5 mm).
- U1: XIAO ESP32-C6 with its own headers soldered in, USB-C overhangs the bottom edge.
- MIC1: INMP441 breakout, DIP-6 style (2x3 pins, 7.62 mm row spacing), L/R tied to GND (left channel).
  CHECK your breakout's pin order against the silkscreen before soldering.

Pin map (matches firmware): mic SCK=D0, WS=D1, SD=D2; display CS=D3, DC=D4, RES=D5, SCL=D8, SDA=D10, BLK=3V3.
