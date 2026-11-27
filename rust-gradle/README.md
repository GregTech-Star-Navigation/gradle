# gradle-rs

Rust implementation baseline for the Gradle `v9.9.3` compatibility project.

## Prerequisites

- Rust 1.100 or newer
- A JDK with `javac` and `jar` on `JAVA_HOME` or `PATH`

From Bash when the Rust toolchain lives under `D:\dev`:

```bash
export PATH="/d/dev/cargo/bin:/d/dev/rustup/toolchains/1.100-x86_64-pc-windows-msvc/bin:$PATH"
export CARGO_HOME='D:/dev/cargo' RUSTUP_HOME='D:/dev/rustup'
cargo test --workspace
```

## Commands

```text
gradle-rs --help
gradle-rs --version
gradle-rs tasks --project-dir path/to/project
gradle-rs build --project-dir path/to/project
gradle-rs build --dry-run --project-dir path/to/project
gradle-rs clean --project-dir path/to/project
```

The current baseline statically reads `settings.gradle(.kts)` and a restricted Java build declaration. It supports project discovery, the built-in Java task graph, external `javac`/`jar` execution, resources, JAR output, clean, and input/output snapshots.

Implemented: single-project Java builds, basic included projects, `rootProject.name`, `include`, Java plugin detection, source/target compatibility forwarding, JDK version parsing, stable command diagnostics, dry-run task plans.

Not implemented: arbitrary Groovy/Kotlin execution, Maven dependency resolution, incremental/build cache, daemon, parallel scheduling, JVM plugin loading, Tooling API, configuration cache, and full Gradle compatibility.
