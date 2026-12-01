# Aggressors

Both aggressors here are GPDMA1 channels rather than threads. There is one Cortex-M33 core and no SMP, so an aggressor thread would put its own cycles inside the measured window and read as contention without anything being contended, while a DMA channel is a second master on the bus matrix and gives the arbiter a real decision.

`gpdma_m2m` moves bytes endlessly between two buffers inside the region the caller chose, on a circular linked list so it repeats without the core touching it. It answers whether contention exists, and its transfer count is the evidence that the channel ran, since a channel that never started produces the same telemetry as one that caused no contention.

`gpdma_stress` runs on channels 12 to 15, the only GPDMA1 channels on this part with 2D addressing, and is gated by a TIM2 trigger. It answers what the cost follows, sweeping byte rate, transaction rate, channel count and stride, and every knob is read when the channels start, so no configuration needs its own binary. Its numbers are not comparable with those of `gpdma_m2m`, because the channels and the trigger differ.

The microphone path is a realistic periodic requester, 16.23 kHz capture through circular DMA, and it lives in `platform/stm32u5/audio.c` because the firmware runs it in every experiment. Wi-Fi traffic over the EMW3080 SPI DMA is declared in `laxity.toml` and has never been measured.
