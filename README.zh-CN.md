# TimeFault

**时间故障注入与时间模拟测试基础设施（Temporal Chaos Testing Infrastructure）**

> **在时间击垮你的软件之前，先击垮时间。**
> **Break Time Before Time Breaks Your Software.**

[English](README.md) | 简体中文

TimeFault 是面向多语言的时间故障注入、时间模拟、时间边界测试与确定性回放基础设施。
它让开发者在可控的虚拟时间环境中测试闰年、2 月 29 日、月末/年末/季度末、夏令时切换、
时钟回拨、时钟漂移、NTP 偏移、Token 过期、定时任务重试、2038 年边界等场景。

**一份场景定义 → 多种语言运行时执行 → 同一份报告标准。**

## 核心原则

不存在能够安全、透明地修改所有语言、所有进程、所有系统时钟的通用 Fake Clock。
TimeFault 明确区分并独立控制：

1. **Wall Clock（墙上时钟）**：冻结、推进、回拨、跳变、设置。
2. **Monotonic Clock（单调时钟）**：永不倒退——即使墙上时钟被回拨。
3. **Timer（定时器）**：在精确的虚拟到期时刻触发，并明确绑定 wall 或 monotonic 时钟域。
4. **Timezone（时区）**：使用真实 IANA 规则（`chrono-tz` / `zoneinfo` / `Intl`），正确处理 DST 空洞（gap）与重复（fold）。
5. **Scheduler（调度器）**：确定性模拟 cron / interval / delay、重试、超时、过期与去重。
6. **Clock Rate / Drift / Jump / Rollback**：加速、减速、持续漂移、NTP 偏移、时钟跳跃与回拨。
7. **Cluster（集群模拟）**：多节点独立虚拟时钟，逐节点偏移/漂移/跳变与 NTP 重新同步，偏斜以集群真实时间为基准。

安全承诺：

- **绝不修改宿主机真实系统时间或 NTP 配置**，无需管理员权限。
- **绝不执行场景文件中引用的脚本**；只运行用户在 `--` 之后显式传入的命令。
- 适配器不支持的能力必须明确报告为 `unsupported`（退出码 3），不会静默跳过或伪装成功。
- 每个适配器都提供诚实的能力矩阵（`timefault capabilities`）。

## 快速开始

```bash
cargo build --release -p timefault-cli
./target/release/timefault --version

timefault init
timefault scenarios list
timefault validate scenarios/calendar/leap-year.yaml
timefault run --scenario scenarios/calendar/leap-year.yaml
timefault report latest --format html --output report.html
timefault dashboard --output dashboard.html   # 导出静态自包含 HTML 仪表盘
```

在测试进程中注入虚拟时间（只有显式传入的命令才会执行）：

```bash
# Python
export PYTHONPATH="$PWD/adapters/python/timefault-python:$PWD/adapters/python/pytest-timefault"
timefault run --scenario scenarios/security/token-expiration.yaml -- \
  python -m pytest tests/ -p pytest_timefault

# Node.js
timefault run --scenario scenarios/timezone/dst-spring-forward.yaml -- \
  node --test examples/node/dst_scheduler/scheduler.test.js
```

## CLI 一览

```text
timefault init
timefault scenarios list [--category <c>] [--json]
timefault scenarios show <id>
timefault validate <file>...
timefault run --scenario <file|id> [--timeout 60s] [--adapter <id>] [--json] -- <cmd...>
timefault report [latest|<run-id>] [--format json|markdown|junit|html] [--output <file>]
timefault replay <run-id|latest> [--step N] [--from A --to B]
timefault adapters list | inspect <id>
timefault capabilities
timefault runs [--limit 20]
timefault dashboard [--output timefault-dashboard.html] [--limit 50] [--json]
```

退出码：`0` 通过；`1` 断言或测试命令失败；`2` 参数/校验错误；`3` 不支持的能力；`4` 超时；`5` 进程/IO/回放不一致/内部错误。

## 语言适配器与能力矩阵

| 能力 | engine | Python | Node.js | Rust SDK | Java | Go | .NET |
| --- | --- | --- | --- | --- | --- | --- | --- |
| wall_clock | 是 | 是 | 是 | 是 | 是 | 是 | 是 |
| wall_clock_rollback | 是 | 是 | 是 | 是 | 是 | 是 | 是 |
| monotonic_clock | 是 | 是 | 是 | 是 | 是 | 是 | 是 |
| timer | 是 | 是 | 是 | 是 | 是 | 是 | 是 |
| async_timer | 是（模拟） | 是（asyncio） | 是（Node 22.15+） | 是（`tokio` 特性） | — | — | 是 |
| timezone_database | 是 | 是 | 是 | 是 | 是 | 是 | 是 |
| calendar | 是 | 是 | 是 | 是 | 是 | 是 | 是 |
| scheduler | 是 | — | — | 是 | — | — | — |
| clock_rate | 是 | 是 | 是 | 是 | 是 | 是 | 是 |
| timestamp_bounds | 是 | 是 | 是 | 是 | 是 | 是 | 是 |
| deterministic_replay | 是 | 是 | 是 | 是 | 是 | 是 | 是 |

诚实说明：

- **Python**：`timefault_python.Clock` 是显式虚拟时钟（依赖注入）。`install()` / `--timefault-patch`
  使用纯 Python 透明替换 `time.time`/`time_ns`/`monotonic`/`monotonic_ns`/`sleep`、
  `datetime.datetime.now/utcnow/today`、`datetime.date.today` 以及 `asyncio.BaseEventLoop.time`；
  `time-machine` 仅作为可选后端。Patching 仅限当前进程：patch 之前已绑定的名字、直接调用 OS 时钟的 C 扩展、
  无参数的 `time.localtime()`/`gmtime()` 不会被拦截；已创建的 asyncio 事件循环需调用 `patch_loop(clock, loop)`。
- **Node.js**：`installVirtualClock()` patch 全局 `Date`、`performance.now`、`process.hrtime`、
  `setTimeout`、`setInterval`、`setImmediate`；`node --import timefault-node/register`（Node >= 22.15）
  额外将 `node:timers/promises` 重定向到虚拟时钟。不拦截原生插件、worker 线程以及不带 `new` 的 `Date()`。
- **Rust**：依赖注入（`VClock` + `TimerQueue`），不全局拦截 `std::time` / `chrono`；
  `tokio::time` 通过 `tokio` 特性下的 `tokio_bridge::TokioBridge` 接入（需要 paused Tokio runtime 与 Tokio `test-util`）。
- **Java**：`com.timefault.VirtualClock extends java.time.Clock`，支持虚拟定时器与 `fromEnvironment`；
  仅依赖注入，尚无 JUnit 5 扩展，不拦截 `CompletableFuture.delayed` / `ScheduledExecutorService`。
- **Go**：`Clock` 提供 `Now`/`NowIn`/`ScheduleAfter`/`ScheduleEvery` 与 `FromEnvironment`；
  仅依赖注入，不拦截 `time.After` / `time.NewTimer` / `time.NewTicker`。
- **.NET**：`TimeFault.VirtualTimeProvider : TimeProvider` + 虚拟 `ITimer`；接受 `TimeProvider` 的异步 API
  （`Task.Delay(TimeSpan, TimeProvider)`、`PeriodicTimer`）运行在虚拟时钟上；仅依赖注入，
  `Task.Delay(int)` 与 `DateTime.UtcNow` 仍使用系统时钟。

## 内置场景（22 个）

- **Calendar**：`leap-year`、`non-leap-year`、`february-29`、`month-end`、`year-end`、`quarter-end`
- **Timezone**：`dst-spring-forward`、`dst-fall-back`、`ambiguous-local-time`、`nonexistent-local-time`、`cross-timezone-date`、`timezone-offset-change`
- **Clock**：`clock-freeze`、`clock-forward`、`clock-backward`、`clock-drift`、`clock-skew`
- **Scheduler / Security / System**：`scheduler-retry`、`token-expiration`、`unix-2038-boundary`
- **Distributed**：`clock-skew-cluster`、`ntp-resync-after-jump`（多节点偏斜、漂移、跳变与 NTP 重新同步）

## 报告与回放

- `--format json|markdown|junit|html`，全部由同一份 RunRecord 渲染。
- 报告包含：场景与版本、时区与 tzdata 来源、适配器能力与缺失能力、时间事件流、断言结果、
  失败步骤、重现命令、随机种子、调度器尝试记录、测试命令输出。
- 运行记录默认存入 `.timefault/timefault.db`（SQLite，内置 bundled `rusqlite`）；
  使用 `--no-default-features` 构建时退化为 `.timefault/runs/` 下每运行一个 JSON 文件。
- `timefault dashboard --output dashboard.html` 导出单文件自包含静态仪表盘（内联 CSS/JS、嵌入运行记录 JSON、
  无网络请求、无需 npm 构建）：运行列表、概览、步骤与断言、事件时间线、时钟历史、调度器尝试、集群节点状态与命令输出。
- `timefault replay <run-id>` 使用记录的种子重新执行场景并比较事件流摘要（SHA-256），
  支持 `--step N`、`--from A --to B` 查看时间线。
- **回放范围说明**：回放确定性复现的是**时间事件**（时钟轨迹、断言、调度器模拟）；
  测试进程的网络、文件、随机数等外部输入不会被捕获，因此不宣称整个应用完全可复现。

## 演示

`examples/` 中提供五个可运行演示（详见 [docs/DEMOS.md](docs/DEMOS.md)）：

- **A**：Python 闰年账单日期 Bug 自动发现
- **B**：Node.js 跨夏令时每日任务调度
- **C**：Token 过期与时钟回拨（朴素实现 vs 单调时钟安全实现）
- **D**：2038 年边界与 32 位时间戳溢出
- **E**：重复运行事件摘要一致 + 确定性回放

## 本地测试

```bash
cargo test --workspace
cargo test -p timefault-sdk --features tokio
PYTHONPATH="adapters/python/timefault-python:adapters/python/pytest-timefault" \
  python -m pytest adapters/python/tests -p pytest_timefault -q
(cd adapters/node && npm test)
(cd adapters/java && bash run-tests.sh)
(cd adapters/go && go test ./...)
(cd adapters/dotnet && dotnet run --project TimeFault.Clock.Tests -v q)
```

## 文档

- [ARCHITECTURE.md](ARCHITECTURE.md) — 架构说明
- [docs/SCENARIO_SPEC.md](docs/SCENARIO_SPEC.md) — 场景规范
- [docs/ADAPTER_DEVELOPMENT.md](docs/ADAPTER_DEVELOPMENT.md) — 适配器开发指南
- [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) — 兼容性矩阵与已知限制
- [docs/DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md) — 开发状态与未完成事项
- [docs/PERFORMANCE.md](docs/PERFORMANCE.md) — 实测性能数据
- [ROADMAP.md](ROADMAP.md) · [CHANGELOG.md](CHANGELOG.md) · [SECURITY.md](SECURITY.md)

## 许可证

Apache-2.0 © TimeFault Contributors。
