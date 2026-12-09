# Compiler and training-readiness audit

Audit date: 2026-12-09. Baseline: `c4d3992`, with a pre-existing uncommitted
module-import emitter change and three local example directories. Scope covers
compiler front end/checker/backends/runtime, CLI/manifests/FFI bindings/LSP,
editor integration, grammar/docs, tests, installers, and workflows. This is a
source review plus targeted executable regressions, not a formal soundness proof.

## Decision

Retain the Rust lowering backend and familiar syntax. Replacing the complete
language before measuring model behavior would invalidate examples and training
pairs without proving a token or correctness improvement. First establish a
trustworthy conversion boundary, eliminate semantic disagreement, and measure
actual tokenizer costs. Optional default ownership is a compatible simplification:
`x T` means `x own T`; shared and mutable loans remain explicit.

The previous `STATE.md` declaration of completed hardening was too strong.
Existing tests missed multiple programs that typechecked but compiled incorrectly,
or executed differently between JIT and native backends. Passing the suite is a
necessary gate, not evidence that every accepted program deploys correctly.

## Fixed during this audit

- Generic definition parameters were wildcards. Functions could fabricate `T`
  from an integer, or interchange unrelated parameters. Parameters are now rigid;
  call-site inference uses inference holes before structural compatibility checks.
- Tuple generic substitution ignored nested type parameters and repeated
  arguments. Structural inference now preserves argument agreement and bounds.
- Generic impl receiver indexing discarded concrete type arguments.
- Imports were lowered by textual guesses. Canonical checker resolution now
  drives import targets, including nested, enclosing, and root scopes. Cyclic
  unresolved import lookup now terminates.
- Mutable loans of Copy values emitted assignments to references instead of
  their values; assignments, field/index mutation, and reborrowing were hardened.
- Emitted unary and equal-precedence binary expressions could change grouping.
- JIT short-circuit operators evaluated both sides. Unsigned arithmetic used
  signed operations. Casts were no-ops; floating fields used integer registers.
  Local shadowing leaked bindings outside blocks.
- JIT function lookup used terminal names rather than checked module identities.
  Unsupported builtins and user methods could reach fabricated default results.
  Eligibility now rejects unsupported paths rather than pretending execution.
- The HTTP server accepted unbounded or truncated bodies and unbounded concurrent
  connections. Parsing now has size limits, framing validation, deadlines, and
  bounded active connections. These limits do not turn the helper into a complete
  production HTTP stack; put public deployments behind an appropriate HTTP server.
- Diagnostics could contain unescaped JSON control characters. IDE rename
  accepted reserved words and `_`, producing invalid or changed source.
- Verification included untracked local examples, with a special-case scratch
  directory exclusion. Gates now derive their example scope from tracked files.
- A syntax-tree Rust importer, native-verified parallel corpus pipeline, tokenizer
  accounting, and rejection artifacts establish a reproducible training path.

The exact regression names and executable verification results live with the
corresponding tests and in the current `STATE.md` verification record.

## Remaining architecture risks

### Shared semantic representation

`check/`, `emit/`, `jit.rs`, and `ide.rs` duplicate builtin/method inventories.
These are language-level specializations, not evidence of hardcoding individual
examples, but duplicated definitions allow drift. Checked function identity is
now shared with JIT; the next architecture step is a typed intermediate
representation with canonical symbol IDs, explicit ownership operations, and
explicit runtime intrinsics. Generate backend eligibility and editor signatures
from those definitions. Do this incrementally behind parity tests, not as a
single replacement of the compiler.

### Backend coverage and memory lifetime

Tier 1 supports a subset. Traits, closures, error-union lifting, network handles,
and several compound constructs require native fallback. Keep fallback explicit
and test the actual backend used; native fallback success is not JIT coverage.
The handwritten `korr-rt` JIT ABI allocates strings, vectors, and maps with
process-lifetime storage. A long-lived embedding needs per-session allocation
ownership and reclamation before use as an unbounded training or agent service.
Native emitted Rust has a separate ownership-based runtime.

### Type identity and generics

`Index::canonicalize` still resolves some unqualified named types through global
short-name searches. Same-name types in distinct modules need comprehensive
lexical-resolution tests and canonical type IDs. Anonymous typed error unions
containing generic parameters need a dedicated generic emission design. External
Rust type contracts and FFI need explicit supported declarations rather than
accepting arbitrary names. The checker remains incomplete compared with rustc;
compile emitted Rust in the deployment and training gates.

### Tooling and distribution

The existing FFI `bindgen` command uses its own Rust tokenizer, not the new body
importer's `syn` AST. It skips unsupported declarations and cannot replace
Cargo/rustc resolution. Manifests and LSP messages also use handwritten parsers;
maintain adversarial input coverage before broadening their formats. The editor
uses subprocess APIs rather than constructing shell commands for compiler calls;
its completion/hover inventory can still drift from the checker. Source installers
verify downloaded release checksums, but checksum authenticity shares the release
host's trust boundary.

### Training and token claims

No evidence establishes that a small fine-tune is sufficient, or that shorter
source produces fewer total agent tokens. `docs/training.md` defines the
conversion boundary and evaluation protocol. Token counts are tokenizer-specific;
keep accepted/rejected totals and source provenance alongside reports. Broad
“half the tokens” claims require an independent, representative corpus.

## CI and release boundary

The Linux workflow uses the local verification script, then native corpus
validation, tokenizer measurement, pipeline regressions, and installer/editor
syntax checks. macOS/Windows remain separate cross-platform jobs. Training
artifacts are uploaded for review. No release workflow is needed for this audit.
The billing API returned HTTP 404 and the repository has no self-hosted runners.
A separate visibility check confirmed a public repository; GitHub's billing docs
confirm standard hosted runners are free for public repositories. The requested
CI can therefore run on the audit branch without billed compute minutes. No
hosted result is claimed until the actual run completes.
