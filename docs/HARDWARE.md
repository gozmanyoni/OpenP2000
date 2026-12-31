# Hardware

What I found inside my unit:

| Part | Finding on the tested unit |
| --- | --- |
| Unit | Box-P2000 (Box-P260/P2000) |
| SoC | ArkMicro ARK1668 family, one ARM Cortex-A5 core, about 176 MiB of RAM visible to Linux |
| Flash | 128 MiB SLC NAND |
| Display output | 1280x480 |
| Video decoder | Hantro G1 (H.264) |
| GPU | Vivante GC300, 2D only |
| Wi-Fi | Realtek RTL8821CU on USB |
| Bluetooth | Realtek RTL8761B on a serial port |
| Vehicle interface | A separate GD32F105 MCU with its original firmware, linked over a serial port |
| Audio | I2S DAC and ADC; an optional ADAU1701 DSP controlled by the MCU |
| CarPlay authentication | The unit's own Apple authentication chip on I2C |
| Camera input | RN6752 video decoder |

Details and the evidence behind each line are in
[KERNEL_612.md](KERNEL_612.md) and
[vendor-system/SYSTEM.md](vendor-system/SYSTEM.md).

## A second unit: blue, Porsche PCM 3.0

What Thomas Hack found in his, where it differs or confirms the table:

| Part | Finding |
| --- | --- |
| Unit | P2000 for the PCM 3.0, blue plastic, no connection for the car's own microphone |
| SoC, MCU | ARK1668 and GD32F105RBT6 (read off the chips) |
| Display output | 400x240. Its pixels are not square: the picture area is 1.80 times as wide as high, measured from a photo, so a circle looks about 8 % too wide |
| Wi-Fi | Realtek on USB, `0bda:c811` (RTL8811CU/8821CU family), runs with the same driver |
| Bluetooth | BT825B module with a Realtek RTL8761 |
| Camera input | works with an aftermarket NTSC camera |
| microSD slot | belongs to the MCU, only for its updates: see [SAFETY.md](SAFETY.md#flashing) |
| Kernel and boot loaders | the vendor's package for the PCM has the same as the one for BMW |
