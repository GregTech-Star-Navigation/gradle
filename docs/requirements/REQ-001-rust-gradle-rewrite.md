# REQ-001 Rust Gradle 重写

- 状态：实施中
- 日期：2026-11-27
- 目标仓库：`GregTech-Star-Navigation/gradle`
- 上游仓库：`gradle/gradle`
- 实现基线：上游标签 `v9.9.3`，提交 `0dd6ee0b627383856db81ba6635c3fc6718160ce`
- 当前状态：Windows 已验证 Java 构建基线、离线 Maven 本地解析和 SHA-256 校验、项目路径检查与构建产物发布。网络依赖解析及后续兼容阶段仍在实施。

## 1. 要做什么

在 Gradle 官方仓库 fork 的基础上，建立一个 Rust 实现的 Gradle 兼容构建系统。目标基线为 Gradle 9.x 的 `v9.9.3`，最终覆盖 Gradle 的核心用户可见能力：命令行启动、项目与任务模型、任务图、增量与并行执行、依赖解析与缓存、Java/Kotlin/Groovy 构建、测试与发布、Wrapper、Daemon、Build Cache、Configuration Cache、Toolchains、多项目与 Composite Build、Groovy DSL、Kotlin DSL，以及常见现有 Gradle 插件的兼容桥接。

Rust 实现必须使用明确的所有权、借用和生命周期边界管理核心状态，避免以 JVM GC 作为执行引擎的内存管理基础。Java 编译链需要能探测、选择并调用 JDK 8/11/17/21/25 工具链；优先评估并复用组织内 `GregTech-Star-Navigation/vmless-jdk` 的 Rust 内存层和原生 `javac.exe`/`jar.exe` 能力，但必须保留对外部标准 JDK 的兼容。

实现策略允许阅读和参考 Gradle 公开源码、公开文档、公开测试与行为；新实现以 Rust 代码为主，并记录与 Gradle 行为的兼容映射。仓库需要保持上游同步能力，Rust 实现相关代码、文档和测试应有清晰的目录边界，不把上游 Gradle 的 Java/Kotlin 实现误称为 Rust 兼容实现。

## 2. 不做什么

- 不承诺在第一阶段一次性完成全部 Gradle 9.x 功能；全量兼容是最终目标，必须拆成可编译、可验证的阶段。
- 不修改或破坏上游 Gradle 的既有构建入口、测试资产和许可证文件；上游代码与 Rust 实现先并存。
- 不把单一 JDK 25 实现当作所有 JDK 版本的替代品；JDK 8/11/17/21/25 的工具链探测与失败语义需要分别验证。
- 不通过复制 JVM 垃圾回收器或把整个 Gradle 嵌入 JVM 来冒充 Rust 内存管理；必要的 JVM/插件桥接必须是边界清晰、可禁用、可替换的兼容层。
- 不在没有行为测试或实际构建证据的情况下宣称“功能与 Gradle 一模一样”。兼容差异必须记录并逐项缩小。
- 不在第一阶段引入与目标无关的 IDE、云服务或自定义远程基础设施。

## 3. 验收标准

### 3.1 仓库与工程基线

1. `origin` 指向 `https://github.com/GregTech-Star-Navigation/gradle.git`，`upstream` 指向 `https://github.com/gradle/gradle.git`，当前实现分支基于可读取的 `v9.9.3` 提交。
2. Rust 实现有独立工程目录、许可证/说明和测试入口，不影响上游 Gradle 的既有源码布局。
3. 在 Windows、Linux、macOS 的 CI 或等价本机环境中，Rust 工程可执行 `cargo test --workspace`；第一阶段不依赖网络才能运行核心单元测试。

### 3.2 Java 构建最小闭环

4. 给定一个包含 `settings.gradle`/`settings.gradle.kts` 和 Java 源文件的最小项目，Rust CLI 可以识别项目、解析基础脚本、生成任务图并执行 `compileJava`、资源处理、`jar` 和 `clean`。
5. Rust CLI 可以使用外部 JDK 8/11/17/21/25 中至少两个版本完成 Java 编译，并对缺失工具链、版本不匹配、编译失败返回稳定的非零退出码和可读诊断。
6. Rust CLI 可以解析 Maven 坐标和仓库配置，下载或复用本地缓存中的编译依赖；离线模式在缓存完整时不访问网络。
7. 单项目和至少两个相互依赖的多项目构建都能完成，任务依赖顺序与产物路径可验证。

### 3.3 兼容能力与验证

8. Groovy DSL 和 Kotlin DSL 各有可执行的最小样例，样例结果与对应 Gradle 9.x 构建的任务、退出码和关键产物一致。
9. Rust 原生插件 API 至少能注册任务和配置 Java 项目；现有 Gradle 插件桥接路线有明确协议、隔离边界和失败行为，并有一个可运行的验证样例。
10. 任务输入/输出指纹、增量执行、并行执行、Daemon、Build Cache、Configuration Cache、Toolchains、Wrapper、Composite Build、测试和发布能力按阶段加入，每项都有对应回归用例或明确的未实现状态。
11. 每个阶段在本需求文档的验收记录中填写真实运行命令和实际输出；没有运行结果的条目不得标记完成。

## 4. 已知约束

- 当前目录为 `D:\ReGradle`，组织 fork 为 `GregTech-Star-Navigation/gradle`，`origin` 与 `upstream` 已配置。
- Gradle 官方 `v9.9.3` 标签可从 `upstream` 读取；当前工作分支为 `rust-gradle-v9.9.3`，不要把组织 `origin/master` 的 10.0.0 开发线当作实现基线。
- Gradle 官方架构文档把系统拆成 CLI client、daemon、worker processes，并把状态分成 process/session/build tree/build/project；构建生命周期分初始化、配置、执行三阶段，任务图在配置阶段形成。证据：`architecture/runtimes.md`、`architecture/build-state-model.md`、`architecture/build-execution-model.md`，以及 [Gradle Build Lifecycle](https://docs.gradle.org/current/userguide/build_lifecycle_intermediate.md)，2026-11-27。
- Gradle 9.9.3 兼容文档显示 Gradle 自身运行需要 Java 17–27；Java 8/11/17/21/25 是工具链/编译维度，不能作为“Gradle 自身运行时全部版本”的承诺。证据：[Compatibility Matrix](https://docs.gradle.org/current/userguide/compatibility.md)，2026-11-27。
- Gradle 新配置 API大量使用懒属性 `Property<T>`/`Provider<T>`，以避免配置顺序问题。证据：`architecture/standards/0006-use-of-provider-apis-in-gradle.md`，2024-06-21 接受。
- 组织仓库 `GregTech-Star-Navigation/vmless-jdk` 为 GPL-2.0-only，多 crate Rust 项目，公开结构包含 `rustjavac`、`librustjrt`、`jdk-attach`、`jdk-crypto`、`jdk-gui`、`jdk-jfr`、`jdk-krb`、`jdk-tools`、`rustcore`；`rustjavac` 依赖 `librustjrt`、`vmless-attach` 和 Cranelift。证据：仓库 GitHub API tree 与 `rustjavac/Cargo.toml`、`librustjrt/Cargo.toml`，2026-11-27。
- `vmless-jdk25` 是 Windows x86_64 的 JDK 25 打包物，公开文件包含 `javac.exe`、`jar.exe`、受限的 `javap`/`jdeps`、`rustcore.dll` 和 `lib/modules`，没有 `bin/java`；因此它不能直接满足 Gradle daemon 或自动 Java Toolchain 的标准发现契约。证据：综合调研代理核对的 `D:\vmless\vmless-jdk25\README.md` 与 release 文件清单，2026-11-27。
- `vmless-jdk` 的公开接口文档描述的是 JDK 25 工具链：`javac` 接受 `-d`、`-cp`、`-encoding` 等参数，`jar`/其他工具有独立 CLI；其支持矩阵和状态文档存在明确未完成项。因此不能从现有证据推断它已经提供 JDK 8/11/17/21/25 五套 toolchain。证据：`vmless-jdk/docs/接口.md`、`docs/支持矩阵.md`、`docs/状态.md`，2026-11-18。
- `vmless-jdk` 的源码仓库路径和发布包不是同一个工作树；调研发现其 `rustjavac/Cargo.toml` 存在相对 `jdk-attach` 路径问题，当前没有新鲜 `cargo` 构建证据。`librustjrt` 适合隔离 VM/脚本运行时，不应假设为 Gradle 状态模型的通用内存层。
- `vmless-jdk` 使用 GPL-2.0-only，而 Gradle 官方仓库使用 Apache-2.0；第一阶段不直接把 GPL crate 静态链接进 Gradle Rust workspace，先以外部可执行文件/独立适配进程为边界，并单独做许可证审查。
- 本机当前 shell 的 `PATH` 中没有 `rustc`/`cargo`，Java 是 OpenJDK 25.0.5；Rust 工程编译前需要安装或显式配置 Rust 工具链。
- GitHub/Git 访问使用代理 `http://127.0.0.1:7897`；工作树采用稀疏检出以降低 Gradle 大仓库传输量。当前已修复一次稀疏检出导致的伪删除，工作树现在只剩需求文档新增。

## 5. 调研结论

### 5.1 Gradle 运行模型

Gradle 不是单一任务执行器，而是多个运行时和生命周期状态的组合：CLI 负责定位/启动/连接 daemon；daemon 每次只执行一个请求并持有构建状态；worker 负责编译或测试等隔离工作。一次构建按 initialization、configuration、execution 三阶段推进，Settings 决定项目和 included builds，Project 配置任务，任务图在 execution 前形成。Rust 版本必须先抽象这些边界，再实现任务动作。

### 5.2 Rust 最小可行路线

第一阶段不尝试在 Rust 中重写 JVM、Groovy 或 Kotlin 编译器，也不把现有 Gradle 插件直接“翻译”为 Rust。先实现独立的 Rust CLI/daemon 核心：参数解析、项目发现、受限脚本解释、任务注册/依赖、DAG 调度、进程执行、JDK 探测、JavaCompile/ProcessResources/Jar/Clean。脚本层先支持能映射到声明式模型的 `plugins`、`repositories`、`dependencies`、`sourceSets`、`java.toolchain`、`tasks` 常用子集；遇到动态 Groovy/Kotlin 代码给出明确不兼容诊断。

Groovy DSL 与 Kotlin DSL 的完整语义依赖 JVM 语言运行时、Gradle 类型装饰和编译缓存。应先实现“行为兼容子集 + 外部 JVM bridge 协议”，协议承载 Settings/Project/Task/Property/Provider 的声明事件；之后再决定是否嵌入 Groovy/Kotlin 运行时。现有二进制 Gradle 插件同样先通过隔离 JVM worker/bridge 运行，Rust 原生插件 API 独立设计；不能把“能加载 JAR”当成完整插件兼容。

### 5.3 `vmless-jdk` 复用边界

可复用的是外部工具调用契约和独立 Rust 内存/JDK 工程的经验，尤其是 `javac`/`jar` 的进程接口、JDK 25 编译验证和 `librustjrt` 的内存设计参考。需改造的是版本发现、toolchain metadata、跨平台发布、稳定退出码、stdout/stderr 诊断和 Gradle task integration。不能依赖的是它已经覆盖 JDK 8/11/17/21/25、能直接作为 Gradle crate 依赖、或已完成完整 JDK 兼容；这些都没有公开证据。

## 6. 实施方案

### 阶段 0：工程基线与兼容探针

- 新增独立 Rust workspace（建议 `rust-gradle/`），不改上游 Gradle 子项目。
- 建立 `gradle-rs-cli`、`gradle-rs-model`、`gradle-rs-engine`、`gradle-rs-jvm`、`gradle-rs-script`、`gradle-rs-cache` 的最小 crate 边界；先只依赖 Rust 标准库和已审查的轻量依赖。
- CLI 支持 `--version`、`--help`、`tasks`、`--dry-run`，并产出 JSON/文本任务图。
- 写一个行为探针套件，对同一最小项目分别运行 Gradle 9.9.3 和 Rust CLI，记录退出码、任务顺序、诊断和产物清单。

### 阶段 1：Java 单项目闭环与最小 JVM ABI 桩

- 实现 `settings.gradle(.kts)` 的项目名、根目录和 `include` 发现；第一版 build script 只接受通过行为探针冻结的高频声明块，动态语句返回带文件/行列号的诊断。
- 实现 JDK 安装扫描：`JAVA_HOME`、平台默认路径、显式 toolchain path；解析 `java`/`javac`/`jar` 版本并校验 major version。JDK 8 的 Windows 注册表、macOS `/Library/Java`、Linux `update-alternatives` 与 `--release` 差异单独列为验证项。
- 实现 `compileJava`、`processResources`、`classes`、`jar`、`clean`，以子进程调用外部 JDK；`compileJava` 从第一版就接收输入/输出快照接口，但第一阶段先只用于诊断和正确性，不宣称启用增量缓存。
- 提前实现最小 JVM 插件 ABI 桩：`Project`、`Task`、`Plugin`、`ExtensionContainer`、`Property`，让一个真实内部插件或等价 fixture 能在隔离 worker 中完成类加载和任务注册。
- 实现任务输入/输出路径、失败退出码和可重放命令记录；验收矩阵只列真实跑过的版本/平台组合，未实测组合标为未验证。

### 阶段 1.5：依赖与模型冻结

- 实现 Maven repository、坐标解析、本地缓存、离线模式和 checksum；先支持 POM 的常用依赖/传递依赖子集。
- 实现 root project/subprojects/included build 的静态发现、项目间 artifact 依赖和跨项目任务图。
- 冻结 `model` crate 的所有权、生命周期、Provider/Property 和任务输入输出契约；在模型冻结前不承诺稳定的 Rust 原生插件 API。

本轮验收分为两项。计划已独立审查，约定如下。

1. Java 构建与清理先验证项目及生成目录的边界。项目名按路径段校验，实际项目目录必须位于构建根目录内，保护已声明的项目和固定输出目录免受已有链接或重解析点重定向。用临时项目验证拒绝结果和文件保留，运行 Java 构建 smoke 验证正常路径。
2. 对本地仓库选中的 POM、父 POM、BOM 和 JAR 校验同名 `.sha256` 文件。摘要格式为单个 64 位十六进制字符串，容许外围空白。摘要文件缺失时沿用现有的本地仓库行为。摘要文件无效、不可读或内容不符时，返回带路径的错误。POM 校验与解析使用同一份字节，JAR 摘要通过流式读取计算。用本地 fixture 和 `cargo test --workspace --locked --offline` 验证通过、缺失和失败分支。

### 阶段 2：基础 DSL 与插件桥

- 通过真实项目行为探针统计高频 API 调用面，冻结 Groovy/Kotlin DSL 的第一版清单、忽略项白名单和不支持诊断；不要把“声明式子集”作为无界承诺。
- Groovy/Kotlin DSL 各自建立声明式 AST/事件模型和错误位置映射；动态代码进入隔离 JVM bridge 或明确 unsupported 分支。
- 在模型冻结后，以 feature flag 发布 Rust 原生插件 API；现有 Java/Groovy/Kotlin 二进制插件继续通过独立 JVM worker/bridge，限制 classpath、协议和生命周期，记录不兼容 API。

### 阶段 3：增量、并行、Daemon 与缓存

- 用内容哈希和声明式输入/输出实现增量任务；再实现本地 build cache 和并行 DAG 调度。
- CLI/daemon 使用本地 socket，复用 Gradle 已有的 client/daemon 生命周期语义；daemon 状态不跨越不安全的 Rust 借用边界，跨请求状态采用受控所有权容器和版本化缓存。

### 阶段 4：高级兼容

- Configuration Cache、Wrapper、Composite Build、Tooling API、测试/发布、Java/Kotlin/Groovy 编译任务、文件系统 watching、IDE 模型和更多 Gradle 公共 API 按兼容矩阵推进。
- 对每个功能建立与 Gradle 9.9.3 的 golden fixture；兼容差异写进 `docs/`，不以“实现了入口”代替行为验收。

### `vmless-jdk` 接入策略

- 第一阶段通过 `JdkToolchain` trait/命令适配器调用外部 `javac`/`jar`，支持标准 JDK 和 vmless 产物路径。
- 只有在许可证、ABI、版本 metadata 和跨平台测试明确后，才考虑把可独立授权的 crate 以可选 feature 或独立进程接入；`librustjrt` 不作为 Gradle 核心必选依赖。
- JDK 8/11/17/21/25 的验收以真实安装目录和 `javac -version`/编译产物为准，不能用 vmless JDK 25 的文档替代其他版本证据。

### 上游同步策略

- Rust 实现分支基于 `v9.9.3`，上游同步只进入单独的 `sync/upstream-*` 分支；先同步文档/测试，再评估源码冲突。
- 不把上游 Gradle 的版本升级自动等同于 Rust 实现兼容升级；每次升级都要重跑行为探针矩阵。

## 7. 计划审查

2026-11-27 已完成独立审查，结论选择 A：先做声明式 DSL 子集与外部 JVM bridge/外部 JDK 进程，不在第一阶段嵌入完整 Groovy/Kotlin 运行时。原因是完整运行时要求先具备全量 `org.gradle.api` 对象模型、脚本编译链和插件 ABI，反而会阻塞 Java 构建闭环。

审查修订已落实：

- `compileJava` 第一阶段就接收输入/输出快照接口，先用于正确性和诊断，再启用增量与缓存。
- DSL 子集必须由真实行为探针统计高频调用面后冻结，并提供忽略白名单和带位置的 unsupported 诊断，不能做无界“子集”承诺。
- JDK 8/11/17/21/25 与全平台只记录真实跑过的组合；JDK 8 的发现路径和 `--release` 差异单独验证。
- 最小 JVM 插件 ABI 桩（`Project`、`Task`、`Plugin`、`ExtensionContainer`、`Property`）提前到阶段 1，原生 Rust 插件 API 延后到模型 crate 冻结后并用 feature flag 隔离。
- `vmless-jdk` 保持外部可执行文件/独立进程边界，禁止静态链接 `librustjrt`；其 JDK 25 Windows 工具包不能推导出其他 JDK 版本支持。

审查代理结论：选择 A；P0 关注 `compileJava` 语义、DSL 子集边界和 JDK 验收矩阵，P1 关注插件 ABI 桩前置和原生 API 延后，P2 关注 GPL crate 隔离与更简单的阶段 1 专用描述文件路线。已核对并修订，无未处理的 P0/P1。

## 8. 验收记录

| 标准 | 命令 | 实际输出 | 日期 | 状态 |
| --- | --- | --- | --- | --- |
| 1 | `git remote -v && git show -s --format=%H rust-gradle-v9.9.3` | `origin=GregTech-Star-Navigation/gradle`；`upstream=gradle/gradle`；基线 `0dd6ee0b627...` | 2026-11-27 | 已完成 |
| 2 | `git show --stat 66f9aefc196` | 独立 `rust-gradle/` workspace，4 个 crate、README、fixture 和 smoke 脚本已合并；上游 Gradle 源码未改动 | 2026-11-28 | 已完成 |
| 3 | 在 `rust-gradle` 执行 `cargo fmt --all -- --check` 和 `cargo test --workspace --locked --offline` | 0.3.3 格式检查通过。CLI 3、引擎 6、输出边界 11、JVM 3、Maven 14、模型 2，共 39 项通过，文档测试通过 | 2026-12-17 | Windows 已验证，Linux/macOS 待验证 |
| 4 | `bash rust-gradle/tests/smoke.sh`，指定 Rust 1.100 和 Zulu JDK 25 | `gradle-rs smoke: ok`。验证 `:compileJava`、`:processResources`、`:classes`、`:jar`、`:build`、`:clean`，以及 class 文件和带资源的 JAR | 2026-12-17 | Windows/JDK 25 已验证 |
| 4 补充 | `cargo test -p gradle-rs-engine --locked --offline`（包含在第 3 项） | 已有链接、Windows junction 和重叠项目目录被拒绝。模拟文件占用，验证 JAR 发布失败与目录发布中途失败均保留旧文件 | 2026-12-17 | Windows 已验证 |
| 5 | PowerShell 分别设置 `JAVA_HOME`，在最小项目副本执行 `gradle-rs build` 和 `jar tf` | `javac 1.8.0_504`、`17.0.20.1`、`21.0.12.1`、`25.0.4.1` 均输出 `RESULT=ok`。四组 JAR 均含 `demo/Hello.class` 和 `message.txt` | 2026-12-17 | Windows 多 JDK 编译已验证，脚本声明的工具链选择待实现 |
| 6 | `cargo test --workspace --locked --offline` | Maven 14 项通过，覆盖本地坐标、POM 继承、BOM、传递依赖、依赖范围过滤，以及 POM 和 JAR 的可选 SHA-256 校验 | 2026-12-17 | 离线子集已验证，网络下载待实现 |
| 7 | `bash rust-gradle/tests/smoke.sh` | `:app:build` 先构建 `:api:jar`，使用项目 JAR 和本地 Maven helper JAR 生成 `fixture/app/App.class`，输出 `gradle-rs smoke: ok` | 2026-12-17 | Windows/JDK 25 已验证基础多项目依赖 |
| 8 | `gradle --offline --console=plain -p <fixture> <task>` 与 `gradle-rs --project-dir <fixture> <task>`（Windows/JDK 25，同样例的独立副本） | Gradle 9.9.3 与 `gradle-rs 0.3.1` 的 Groovy DSL `build`、Kotlin DSL `build` 和离线 Maven `:app:build` 均退出 0。`jar tf` 确认两个单项目含 `demo/Hello.class`、`message.txt`，多项目含 `fixture/app/App.class`。Gradle 的 `build` 另有 `assemble`、测试和 `check` 任务。重复构建时 Gradle 标记编译、资源与打包为 `UP-TO-DATE`，Rust 版继续执行三个任务 | 2026-11-28 | 关键产物已对照，任务和 DSL 兼容性未完成 |
| 8 补充 | `javap -p -c -s`、`javap -p -c -l`、`clean --dry-run`、`:clean --dry-run` | 三个样例类的方法签名和指令反汇编一致。Gradle 生成局部变量表，Rust 版缺少该调试信息。多项目执行 `clean --dry-run` 时 Gradle 选中根项目、`:api` 和 `:app`，Rust 版只选中根项目。两者执行 `:clean --dry-run` 都只选中根项目 | 2026-11-28 | 已记录差异 |
| 9 | 插件/API fixture | 当前没有 JVM 插件桥或稳定 Rust 原生插件 API；动态 DSL 会返回带文件行号的 unsupported 诊断 | 2026-11-28 | 未完成 |
| 10 | 阶段清单核对 | 输入/输出快照已记录；增量、并行、Daemon、Build Cache、Configuration Cache、Wrapper、Composite Build、测试/发布仍待实现 | 2026-11-28 | 部分完成 |
| 11 | 本表命令与输出 | 所有已标记完成的条目都有实际命令和输出；未实现项明确保留未完成状态 | 2026-11-28 | 已完成 |
