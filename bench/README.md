# Benchmarks

Three directories live here. `kernels/` measures a unit of work in isolation, `aggressors/` adds controlled competing traffic, and `sweeps/` holds the campaign scripts and the reports that cross the two.

A tuning study is a sweep rather than a directory of its own. What it finds becomes a coefficient in `profiles/stm32u585.characterisation.toml`, which the audit reads, and no runtime placement policy consumes it.

Every run warms up first, reports median and p99 rather than the mean, uses at least thirty repetitions, randomises the order of configurations so drift does not correlate with run index, and records the null probe overhead beside the result.
