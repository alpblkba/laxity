# Reference application: activity-sensing node

This directory holds this README and no implementation. The node below is a design, and the firmware runs only the part of it described below.

| Tenant | Kind | Criticality | Notes |
|---|---|---|---|
| IMU acquisition | RTOS thread | hard | periodic sensor stream |
| Audio acquisition and DSP | RTOS thread, DMA fed | hard | microphone capture, RMS and FFT |
| HAR inference | Laxity job | soft | pretrained ST Edge AI model |
| Wi-Fi telemetry | RTOS thread | best effort | optional |
| Environmental sensors | RTOS thread | best effort | temperature, humidity, pressure |

Hard tenants are RTOS threads rather than Laxity jobs, since Laxity rejects hard criticality for inference and does not pretend to schedule the acquisition path.

The firmware runs part of this design. `firmware/stm32u585/Src/app_threadx.c` creates the measurement thread at ThreadX priority 15, the audio thread at 13, the IMU thread at 14 and the export thread at 20, plus a network thread at 12 when `LAXITY_NET_ENABLE` is set, so acquisition preempts inference and not the other way round.

The acquisition deadline follows from the acquisition path rather than being chosen.

```
T_block  = N / fs          = 512 / 16000   = 32 ms
C_budget = T_block * f_CPU = 0.032 * 160e6 = 5,120,000 cycles
```

`platform/stm32u5/audio.h` corrects the rate that arithmetic uses. The part runs at 2.857 MHz divided by 176, or 16.23 kHz, because the decimation ratio is an integer, so a half buffer fills about every 31.5 ms. `laxity.toml` declares the deadline as 5046524 cycles, which is the real rate's figure, with the nominal one named in a comment beside it.

The CPU has to finish a half buffer before circular DMA overwrites it. Missing that corrupts the window, which is how a timing failure becomes an observable output failure.

What this node would show is that adding inference to the acquisition path costs that path its windows, and the one paired run lost none. `bench/sweeps/audio_loss_run.sh` took two 75 second captures on 3 October 2026 from image `0b78c30a`. In `20261003T001044Z-audio-infer-on` inference is the victim, and in `20261003T001206Z-audio-infer-off` the console's `t` arm times a DMA transfer instead. GPDMA1 traffic ran for part of the first capture and all of the second. The audio thread folded 2392 half buffers against 2391 that fit in the elapsed cycles with inference running and 2391 against 2391 without, and `tools/analyse.py` reads no half lost from either.

Zero is what this configuration predicts, so the run confirms the counting path rather than the claim. An inference pass took between 321,155 and 352,313 cycles in the first capture, 2.0 to 2.2 ms at 160 MHz, against a half buffer that fills about every 31.5 ms. The audio thread polls every ThreadX tick at priority 13 and preempts inference at 15, which leaves a pass no way to hold the core across a half. The configurations that could lose one, a pass longer than a half buffer or acquisition ranked below inference, have not been measured. Both captures came from a tree with uncommitted changes, which is why `tools/analyse.py` marks them provisional. The image they carry is the one a clean build of `7b20888f` produced for `20261017T185919Z-df-a1-s2-ag1`, and that commit is the one to rebuild them from.

`qos_audio_buffers` in `platform/stm32u5/audio.c` counts the half buffers the audio thread has folded, every record carries that count in `audio_halves` under wire version 3, and `tools/analyse.py` turns consecutive counts into halves lost against the period the part really fills at. There is no interrupt on half completion: `platform/stm32u5/audio.h` records that a handler firing every half buffer would land inside measured inference windows and add cycles that have nothing to do with the bus. The latency of a late service therefore cannot be read, only the count of what was lost, and that count misses a half overwritten within one buffer period, since the two completion flags are sticky and a third completion sets a bit that is already set.

Audio earns its place without an audio model, since it is a realistic DMA-driven competing workload.

No model is trained. HAR uses the pretrained model from the lab toolchain.
