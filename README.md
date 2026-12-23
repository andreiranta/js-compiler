# js-compiler

An experimental ahead-of-time (AOT) compiler for a subset of JavaScript / TypeScript, with no garbage collector (GC), written in Rust with a minimal C runtime and a TypeScript standard library. It compiles JavaScript/TypeScript directly to native machine code using [Cranelift](https://cranelift.dev/) and uses compile-time type inference to keep numeric arrays unboxed and close to C memory layout.

It replaces the garbage collector with a reference counting (ARC) memory strategy (similar to languages like Swift). However, to improve performance, it optimizes when possible so the ARC isn't used.

Currently it scans the code to detect types and the program behaviour at compile time. In the future I want it to be able to scan types for .ts files and use that aswell.

```bash
cargo run -- -i ./test/array-index-of.ts -o app && ./app 
```

> **Status:** Early-stage prototype. Expect breaking changes, limited syntax coverage, and unoptimized edge cases while the core architecture evolves.

## Why This Exists

The project explores how far a lightweight AOT compiler can push TypeScript performance and simplicity without a garbage collector or a heavy runtime object model. It's meant to be as close as js/ts (with some divergences):

- **Unboxed numeric storage:** Constraint-based type inference separates homogeneous numeric arrays (`ArrF64`, raw contiguous `f64` buffers) from heterogeneous arrays (`ArrDyn`) without requiring manual type annotations.
- **Zero-overhead built-in classes:** Built-ins like `Array` and `console` are modeled as compile-time "dummy classes" (`ClassDef`) rather than runtime objects. No method pointers or class descriptors are stored on built-in instances.
- **Standard library in TypeScript:** Built-in methods are written once in `stdlib/`, embedded into the compiler, and monomorphized into specialized native functions—keeping Rust boilerplate minimal while keeping the door open for Cranelift inlining later.
- **Deterministic reference counting:** Heap values use explicit `rt_retain` / `rt_release` calls (with compile-time borrowing for eligible local reads) instead of a tracing GC. Static string literals use static refcounts and are never heap-freed.

## Architecture

The compiler deliberately skips a separate MIR/HIR layer to keep iteration fast, lowering analyzed AST nodes directly to Cranelift IR:

```text
.ts source + stdlib/*.ts
        │
        ▼
  crates/parser      (Oxc parser -> custom AST; pins stdlib method clones)
        │
        ▼
  crates/analysis    (constraint-based inference + ClassDef registry)
        │
        ▼
  crates/compiler    (direct AST-to-Cranelift x86-64 lowering + C runtime)
        │
        ▼
  output.o -> native binary
```

### How the "Dummy Class" Standard Library Works

Built-in types are registered once in `crates/analysis/src/classes.rs` via `ClassDef`:

- **Native methods (`MethodKind::Native`)** dispatch directly to compiler/runtime primitives (e.g. `console.log` avoids boxing `f64` arguments).
- **TypeScript methods (`MethodKind::Ts`)** live in `stdlib/` (such as `stdlib/array.ts`), are embedded via `include_str!`, and have their `class` wrapper erased during parsing. Each method is cloned into specialized top-level functions named:

  ```text
  __builtin_{Class}__{method}__{spec}
  ```

  where `{spec}` is one of `f64`, `f64_dyn`, `dyn`, or `any`, each with fresh `BindingId`s and `ArraySiteId`s so callers never widen each other's types.
- **Contract metadata:** `MethodDef` tracks arity, return type (`MemberType`), `mutates_self`, and `stores_args`. Setting `stores_args: true` tells type inference to emit element-widening constraints at call sites (so `nums.push("hi")` still widens `nums` from `ArrF64` to `ArrDyn`, while `nums.indexOf("20")` keeps `nums` unboxed).

Adding a new read-only `Array` method is typically a method body in `stdlib/array.ts` plus one `MethodDef::ts(...)` line in `classes.rs`.

## What Works Today

- **Types & values:** integers and floats (`f64`), booleans, static string literals, tagged immediate/boxed dynamic values
- **Expressions:** arithmetic (`+`, `-`, `*`, `/`, unary `-`), comparisons (`<`, `<=`, `>`, `>=`, `===`, `!==`), logical operators (`&&`, `||` with short-circuiting, `!`), assignment (`=`), update expressions (`++`, `--`)
- **Control flow:** blocks, `let`, `if` / `else`, `while`, `for`, `break`, `continue`
- **Functions:** top-level `function` declarations, forward calls, mutual recursion, `return`
- **Arrays:** literals (`[...]`), `new Array(length)`, bounds-checked indexing (`arr[i]`, `arr[i] = v`), `.length` (inline load on typed arrays), `.push(value)` (via C runtime hook), `.indexOf(target)` (pure TS)
- **Output:** variadic `console.log(...)`

### Example

```ts
let nums = [10, 20, 30];
nums.push(40);
console.log(nums.indexOf(20));    // 1
console.log(nums.indexOf(99));    // -1
console.log(nums.indexOf("20"));  // -1 (keeps `nums` unboxed as ArrF64)

let mixed = [1, "hi", true];
console.log(mixed.indexOf("hi")); // 1
console.log(mixed.indexOf(2));    // -1
```

## Getting Started

### Prerequisites

- Rust toolchain (stable, with Cargo)
- A C compiler and linker (for compiling and linking `crates/compiler/runtime/`)
- x86-64 Linux (currently tested target for emitted ELF64 object files)

### Build & Run

```bash
git clone https://github.com/andreiranta/js-compiler.git
cd rust-ts-compiler
cargo build --release
```

Compile and run a TypeScript file using the CLI flags configured in your workspace:

```bash
cargo run -- -i <path/to/file.ts> -o app && ./app 
```

### Memory Tracing

Pass `--debug-memory` to inspect runtime allocations, reference-count changes, and frees (and verify programs terminate at `live=0`):

```text
[alloc]   obj=0x... type=3 kind=1 len=3 (live=1)
[retain]  obj=0x... type=3 rc=2
[release] obj=0x... type=3 rc=1
...
[release] obj=0x... type=3 rc=0
[free]    obj=0x... type=3 (live=0)
```

*(Here `type=3` is an array; `kind=1` is unboxed `ArrF64`, and `kind=2` is `ArrDyn`.)*

## Project Layout

```text
.
├── crates/
│   ├── ast/src/             # AST definitions (ast.rs, array.rs, ops.rs)
│   ├── parser/src/          # Oxc frontend + stdlib cloning (stdlib.rs)
│   ├── analysis/src/        # Constraint solver + ClassDef registry (classes.rs)
│   └── compiler/
│       ├── src/             # Cranelift lowering, borrowing, runtime bindings
│       └── runtime/         # C runtime (memory, number, string, array, console)
├── stdlib/
│   └── array.ts             # Built-in Array methods written in TypeScript
└── test/                    # Test fixtures
```

## Known Limitations & Roadmap

Current limitations and optimization opportunities visible in the generated disassembly:

- **No user-defined classes, plain objects, closures, or exceptions yet**
- **TypeScript annotations are parsed via Oxc but not yet type-checked/enforced**
- **Loop & codegen optimizations:**
  - Use integer loop counters (`u32`/`i64`) instead of `f64`, hoist `.length` and backing-buffer loads, and elide redundant bounds checks inside simple loops
  - Borrow `__self` for read-only stdlib methods and borrow operands inside `===` comparisons to cut `rt_retain` / `rt_release` calls
  - Skip null/tag checks on pointers statically proven to be `ArrF64` / `ArrDyn`
  - Only emit referenced `TS_SPECS` specializations (avoiding unused `__any` / `__f64_dyn` code)
- **Fast-path `push` in TS:** Split `rt_array_push_*` into raw grow/write/set-length primitives so non-growing pushes stay inside TS and become eligible for inlining
- **Cleanup:** Route `console.log` through `ClassDef` (removing the temporary `Expr::ConsoleLog` node), restrict internal `__rt_*` hooks to `stdlib/` methods, and expand `String` primitives
- **Testing:** Automated `cargo test` runner over `test/` fixtures

## License

MIT License

Copyright (c) 2026 Andrei Ranta

Permission is granted for free use, copying, editing, merging, publishing,
sublicensing, and selling of this software, provided this notice stays intact.

Provided as-is, without warranty or author liability.