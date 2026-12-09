# Code and comments

Mandatory repository rules. More specific mutation, memory and processing rules
are in [fsm.md](fsm.md), [memory.md](memory.md) and [processing.md](processing.md).

## Ownership

- Keep one Rust Core, one directly awaited in-process command bus and one durable
  operation FSM. Add no broker, separate CQRS buses, projection worker or daemon
  without an explicit revised architecture decision.
- Domain owns validation, immutable preview rules and legal transitions.
  Application coordinates use cases through ports. Infrastructure implements
  provider/storage ports. Presentation authenticates, decodes and maps responses.
  `main.rs` composes them. Domain/application must not import Axum, Reqwest, SQLx
  or concrete infrastructure implementations.
- Give functions/modules clear responsibilities. Separate domain decisions,
  provider access and persistence instead of combining them in generic helpers.
  Review responsibilities rather than imposing arbitrary line-count limits.
- Validate external inputs at boundaries. Propagate explicit errors. A default
  must be defined by the contract; fallback values must not conceal failures.

## Comments and compatibility

- Use English for code, comments and technical rules. Use names and types to
  explain execution steps; comments explain rationale, invariants and risks.
- Place concise comments beside non-obvious write-dispatch, persistence, recovery,
  security and compatibility decisions. Do not require comments on every function
  or mandatory comment tags.
- Explain compatibility constraints locally. Persisted Preview fields named
  `spreadsheet`/`view` also represent Docs document/tab targets to preserve journal
  JSON and digests. A rename needs deliberate compatibility handling.
- Put essential rationale in the code comment itself. Optional references must
  not make committed code depend on unpublished local documentation.

## Rust ownership and resource lifetime

- Borrow previews, registry entries and source buffers during a handler. Move owned
  input into its owning stage; clone only for an independent snapshot or shared
  ownership. Prefer iterator adapters over intermediate allocation when readable.
- Share the existing coordinator, journal and provider ports through `Arc`. A bus
  clone shares its writer mutex; constructing a second coordinator is not cloning.
- Use RAII for locks, transactions, descriptors and temporary resources. Hold the
  async writer guard through the complete mutation coordination interval required
  by [fsm.md](fsm.md). Helpers called under that guard must not acquire it again.
  Keep unrelated read-only work outside this critical section.
- Use `Result` and `?` with contextual errors at boundaries. Treat cancellation or
  a transport/storage error after applying is committed as possible interrupted
  execution, never evidence that the provider rejected a write. Preserve the journal for recovery.
- Prefer named stages and descriptive bindings over compressed control flow.
  Add public Rust documentation for changed interfaces, including relevant errors.

## TypeScript boundaries and async lifetime

- Keep strict types. Accept external payloads as `unknown`, validate once at their
  boundary and narrow before use. Preserve missing booleans separately from false,
  and valid numeric zero separately from missing input.
- Use discriminated unions for successful/failed or pending/completed results.
  Use exhaustive dispatch for fixed action sets. Avoid `any`, non-null assertions
  and unchecked casts; validation must justify a boundary assertion.
- Write one logical step per line with consistent indentation. Name phases instead
  of nesting approval, networking and response validation in dense expressions.
- Await promises or explicitly retain and observe their outcomes. Native approval
  resolution and Core acknowledgement are distinct; the latter still gates apply.
  Recheck invocation authority after awaits that cross an effect boundary.
- Bound caches, response bytes, queues and deadlines. Release readers, timers and
  abort resources in `finally`. An unknown acknowledgement remains unknown after
  a late success until the authorized recovery path establishes the result.

## Verification and adoption

- Use the existing formatter/linter/type-check/test toolchain. Integrate FSM matrix
  and layer-dependency checks into `scripts/verify.sh`; violations must fail checks.
  The existing matrix test runs through Cargo; layer-dependency enforcement remains
  adoption work and must not be reported as implemented.
- Naming clarity, responsibility boundaries and comment rationale require review.
  Automated success does not prove these review obligations were met.
- Start adoption in FSM/mutation/approval/journal/recovery; apply rules elsewhere
  when changing that code. Preserve journal formats, digests and public behavior
  during initial adoption.
- Keep transition tables, code and tests aligned. Treat discrepancies as defects;
  do not silently choose whichever version makes a change easiest.
- Do not weaken a rule, remove tests or add a bypass merely to pass verification.
  Present exceptions with the affected rule, reason, risks and alternatives for
  owner decision; record accepted scope in versioned rules. Continue independent
  work while a required decision is pending.
