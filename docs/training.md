# Rust conversion and training data

Korr is intended to keep familiar Rust structure while reducing source tokens.
Whether a small fine-tune is sufficient is an experimental question, not a
compiler guarantee. Evaluate generation accuracy, successful deployment, repair
turns, and total tokens spent reaching a correct result, not only source length.

## Convert a file

```sh
cargo build -p korr-cli --release
./target/release/korr import-rust original.rs > converted.kr
./target/release/korr import-rust --json - < original.rs > converted.kr
```

Converted source goes to stdout. Diagnostics go to stderr; `--json` emits one
JSON object per diagnostic. Exit status is 0 for conversion, 1 for an input or
conversion failure, and 2 for invalid CLI arguments. Conversion failure never
prints partial Korr source. Shell redirection creates an empty destination on
failure; check the exit status before accepting an artifact.

The library API is:

```rust
pub fn import_rust(source: &str) -> Result<String, Vec<ImportDiagnostic>>;
```

Diagnostics contain `code`, `message`, and one-based Rust `line`/`col`.
The converter uses `syn` syntax trees, emits Korr, and checks the complete result.
It does not replace Rust name resolution, borrow checking, or native compilation.
`korr bindgen` remains a separate command for FFI declarations; it does not
translate function bodies.

## Supported boundary

Supported source includes functions, inline function type bounds, named-field
structs, tuple/unit enum variants, nongeneric impls, inline modules, consts,
local bindings, assignments, statement control flow, pattern matching,
closures, tuples, calls, casts, `Result`, `?`, and `vec![...]`/`vec![value; count]`.
By-value parameters omit the optional `own` mode. Rust `&T` and `&mut T`
parameters become `r T` and `w T`; call-site loans are implicit. `&str` and
`&[T]` become `r String` and `r Vec<T>`.

Numeric mappings preserve widths: `i32`/`i64`/`u8`/`u32`/`u64`/`f64` map to
`int`/`long`/`byte`/`uint`/`ulong`/`float`. Platform-sized integers, other widths,
stored references, explicit lifetimes, const generics, async, unsafe, restricted
visibility, arbitrary attributes/macros, trait declarations, external modules,
and arbitrary Rust imports are rejected. There are additional syntax restrictions;
a rejection explains the unsupported construct. Comments and documentation are
omitted. `#[test]` is preserved; semantic attributes are rejected.

This boundary is deliberate. Do not repair rejected files with regular-expression
substitution, silently drop features, or label conversion success as semantic
proof. Add each new construct with negative tests and native differential tests.
A finite input comparison also cannot establish equivalence for all inputs.

## Build a verified corpus

Use trusted standalone executable Rust files. The following command executes both
original and translated programs; it provides no sandbox for untrusted code.
Inputs requiring external crates or library-only entry points need a separate
Cargo-aware validation harness.

```sh
# Python 3.11 or newer
python3 -m venv .venv
.venv/bin/pip install -r scripts/requirements-training.txt
.venv/bin/python scripts/training_corpus.py crates/korr-cli/tests/rust-corpus \
  --output target/training-corpus.jsonl \
  --group korr-regression-corpus --license MIT
```

For every input, the script converts the entire file, compiles original Rust and
translated Korr, executes both with a timeout, and compares successful exit
status, stdout, and stderr. Rejected programs and duplicate source/target pairs
cannot enter the accepted JSONL. Any rejection, or an empty corpus, makes the
command exit nonzero. Original and translated programs use development builds;
overflow and other behavior differences cause rejection rather than being hidden.

Outputs are accepted records, `training-corpus.rejected.jsonl`, and
`training-corpus.summary.jsonl`. Records include source/target hashes, provenance,
caller-supplied license, compiler binary hash, rustc version, tokenizer revision, token counts, and verification
results. License metadata records the caller's assertion; it does not establish
permission to train. Preserve original repository/revision provenance separately
when gathering third-party inputs.

All files with the same `--group` receive the same deterministic train,
validation, or test split. Supply the original repository identity consistently
across runs to prevent file-level leakage. Exact source/target deduplication is
within a run; deduplicate combined corpora and inspect near duplicates before
training. Similar forks should share a group. Keep held-out repositories out of
training regardless of their individual files' conversion success.

## Measure token efficiency

The primary baseline uses `o200k_base`; repeat with `--encoding cl100k_base`
to detect tokenizer-specific improvements. A future training model's actual
tokenizer must be measured before choosing final syntax. Report counts for both
source languages under the same tokenizer and the same behavior checks.

The regression corpus is small and deliberately covers compiler constructs.
It is not a representative sample of production Rust. Report its acceptance
rate and measured savings as a smoke benchmark only. Source comments, whitespace,
and formatting affect token counts; this importer removes comments. The report
measures whole source files, without prompt wrappers, tool output, repair turns,
or inference costs. It cannot substantiate a universal percentage reduction.

Before fine-tuning, expand evaluation to independent repositories spanning CLIs,
services, data processing, libraries, FFI, and error-heavy code. Include unsupported
files in acceptance-rate accounting. Compare original Rust, converted Korr,
zero-shot Korr, and fine-tuned Korr on held-out tasks using identical tools,
execution budgets, and correctness checks. Keep deployment builds and JIT results
in differential testing as separate gates.
