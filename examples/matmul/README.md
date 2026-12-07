# Korr Matrix Multiplication Benchmark

Cache-blocked, B-transposed, 4-way unrolled, multi-threaded `f64` matrix multiplication in pure Korr.

## Run

```sh
korr test examples/matmul
korr run --release examples/matmul
korr run --release examples/matmul -- 1024 8
```
