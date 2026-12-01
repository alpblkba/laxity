# Isolation kernels

`null_probe` measures the measurement: the cycles between two cycle counter reads with nothing between them, and the cycles one record takes through the telemetry ring. It runs first in every sweep over 128 samples, and its median and p99 travel in the telemetry header, so a placement effect of a few hundred cycles can be told apart from the cost of looking.

`read_loop` is a bare CPU read loop, the victim for questions about the memory system rather than about inference. Inference issues a number of loads that depends on the weights and the layer boundaries, so a curve drawn from it mixes the shape of the contention with the shape of the model, while this loop issues a known number of loads over a fixed buffer. Its default buffer is 4 KB, one arena alignment, and which of the two victims runs is chosen at run time from the same image.

Neither kernel includes a vendor header, and `./tools/check-layering.sh` holds them to that.
