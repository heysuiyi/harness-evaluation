# Rust 技术选型与环境检查

检查日期：2026-10-18。用户已确认 React + TypeScript + Vite 前端及 Rust + Axum + Tokio + SQLx 后端，单机先使用 SQLite，团队部署阶段采用 PostgreSQL。下文保留选型依据与环境实测；补充库及其具体版本仍在实施阶段验证。本轮保持文档规划范围，未创建业务工程、安装依赖或调用模型。

## 1. 当前环境实测

| 项目 | 检查结果 | 对开发的影响 |
| --- | --- | --- |
| 操作系统 | Windows 11 专业版，64 位，版本 10.0.26200 | 可直接使用原生 Windows Rust 工具链 |
| 硬件 | 系统报告约 31.1 GiB 内存，16 个逻辑处理器 | 可开展本地编译和服务开发；并发上限需实际压测 |
| rustc / Cargo | 均为 1.98.1 | 已有可运行的工具链 |
| Rust 默认工具链 | stable-x86_64-pc-windows-msvc | 当前只安装 Windows MSVC 目标 |
| Rust 附加组件 | rustfmt、clippy、rust-src 等已安装 | 可进行格式化和静态检查 |
| C/C++ 工具链 | Visual Studio Build Tools 2022，17.14.40，含 x86/x64 VC 工具组件 | MSVC 本机编译依赖已存在 |
| Windows SDK | 检测到 10.0.26100.0 库目录 | 与实际链接验证结果一致 |
| Git | 2.55.0.windows.3 | 命令可用；当前项目目录尚非 Git 仓库 |
| Node.js | v24.21.0 | 前端开发可继续验证包管理环境，本次未构建前端 |
| Docker / Podman / psql | 当前 PATH 未发现命令；未发现名称匹配的 Docker/PostgreSQL 服务 | 不将本地容器或数据库服务视为已经可用 |
| WSL | 状态命令未成功，返回安装引导信息 | 本轮不依赖 WSL |
| CMake / Ninja / Clang | 当前 PATH 未发现命令 | 选择原生依赖时需要再次核查，不代表系统绝对未安装 |
| Python | PATH 指向 WindowsApps 执行别名 | 未验证真实解释器，不作为已具备的脚本运行环境 |

验证方式：在系统临时目录写入无第三方依赖的小程序，使用 `rustc --edition 2024` 编译并运行，成功输出 `rust-toolchain-ok`。这验证了 Rust 编译、MSVC 链接与程序运行链路；不等同于完整框架、TLS 或数据库依赖已编译通过。

`cl` 与 `link` 未直接出现在当前 PowerShell 的 PATH 中，但构建工具检测和 Rust 链接实测均通过，因此无需仅因 PATH 查询结果判断 MSVC 缺失。

## 2. 后端技术组合

| 层次 | 推荐 | 在项目中的用途 |
| --- | --- | --- |
| HTTP 服务 | Axum | 数据、流程、提示词、运行和报告 API |
| 异步运行时 | Tokio | HTTP 调用、任务并发、超时、定时查询与取消协调 |
| 中间件 | Tower / tower-http | 请求追踪、超时、请求体限制等 |
| 数据访问 | SQLx | 显式 SQL、事务、连接池和数据库迁移 |
| 初期数据库 | SQLite | 单机运行、低运维成本的持久化状态 |
| 服务化数据库 | PostgreSQL | 多执行器领取任务和共享状态 |
| Agent HTTP 客户端 | reqwest | 厂商与私有接口的请求、响应及异步任务查询 |
| 序列化 | serde / serde_json | 配置、JSONL、请求映射和结果对象 |
| 运行日志 | tracing / tracing-subscriber | 关联运行、样本、节点与尝试的结构化事件 |
| 脚本 | Rust 内置规则，按需求引入 Rhai | 清洗、转换和规则评分 |

Axum 原生围绕 Tokio、Hyper 和 Tower 工作，适合将 API 和后台执行器组织在同一生态中。这是针对本项目组成方式的推荐，不依赖未经实测的性能排名。[Axum 官方文档](https://docs.rs/axum/latest/axum/)

Tokio 适合大量等待外部 Agent 响应的异步 I/O。CPU 密集的计算与阻塞脚本应进入有并发上限的阻塞任务池或独立进程，避免占用异步工作线程。[Tokio 官方教程](https://tokio.rs/tokio/tutorial)

SQLx 支持 SQLite 与 PostgreSQL，并提供异步数据库访问。运行状态变更、任务领取和版本激活都需要明确事务边界，因此这里优先采用显式 SQL。[SQLx 官方文档](https://docs.rs/sqlx/latest/sqlx/)

reqwest 用于建立项目自己的连接器边界。首版直接适配一种厂商协议和一种私有 HTTP 协议，后续厂商 SDK 也放在连接器内部，避免影响运行与评估模型。[reqwest 官方文档](https://docs.rs/reqwest/latest/reqwest/)

## 3. 为什么首选 Axum

| 选择 | 适用情况 | 本项目判断 |
| --- | --- | --- |
| Axum | 需要自行组合服务、状态管理和异步执行模块 | 首选，项目核心规则可保持清晰边界 |
| Actix Web | 团队已有 Actix Web 经验或成熟模块 | 可作为备选，没有必要仅为本项目从 Axum 转向它 |

Actix Web 同样提供路由、类型化处理、中间件和异步服务能力，是合理备选。首选 Axum 是工程组织决策，不是认定 Actix Web 无法满足需求。[Actix Web 官方说明](https://actix.rs/)

Web 框架解决 API 请求处理，不自动提供持久化 DAG、实验管理、预算账本或提示词优化。上述能力仍按既有规划实现领域状态机。暂不将通用 Agent 框架作为系统核心，因为本项目既要测评模型调用，也要测评不受本系统控制的私有 Agent。

## 4. 数据库与任务方案

首版推荐 SQLite + 单个逻辑调度器 + 有上限的并发执行任务。网络请求可并发，但数据库写事务保持短小；配置 WAL、忙等待和写入策略，避免把一次外部调用包在数据库事务内。

任务表保存 `status`、`available_at`、`attempt_count`、`lease_owner`、`lease_until` 和错误信息。调度器先通过事务或条件更新领取任务，再发起调用；结果写回须验证租约或尝试身份，避免过期执行器覆盖新结果。心跳续租，重启时恢复到期租约。Tokio 内存通道只用于提醒有任务可执行，数据库才是任务事实来源。

需要多执行器或团队服务时，推荐采用 PostgreSQL；领取任务可以使用行锁与 `SKIP LOCKED` 语义，具体事务实现须在对应数据库上测试。SQLite 的写入并发与锁行为不同，不能照搬 PostgreSQL SQL。若开发启动前已确定要多执行器，应直接选择 PostgreSQL，省去迁移成本。

首版不要求 Redis 或独立消息中间件。关系数据库内的任务记录和事务性事件表可以承担低至中等规模的持久化调度；规模是否足够以任务吞吐和数据库锁竞争实测为准。

## 5. 脚本能力

优先将稳定的清洗、字段映射和格式校验写成带配置的 Rust 处理器，减少首版脚本执行范围。需要用户可调整的表达式或规则时，建议选用 Rhai，并限制操作次数、递归深度、输出大小与可调用函数。

Rhai 提供受限的脚本执行环境，但实际权限取决于宿主暴露的函数。不得注册任意文件、进程和网络访问接口。[Rhai 官方说明](https://rhai.rs/book/safety/sandbox.html)

为保持此前规划中的隔离边界，Rhai 应放在单独的脚本执行进程；语言运行限制不替代操作系统资源限制。Windows 上若要承诺强制进程内存限制，应实现 Job Object 等机制；独立进程本身不等于完整安全沙箱。需要复杂 Python 评分库时再增加独立 Python Worker，不要求主服务改用 Python。

## 6. 工程组织建议

后端放在项目的 `backend/` 目录，开始时采用一个 Cargo package，按模块组织，先避免过度拆分 crates。以下路径相对于 `backend/`，完整前后端目录见第 07 篇：

```text
src/
  api/             HTTP 路由与请求模型
  domain/          数据、运行、提示词与评估领域类型
  application/     用例、优化决策与版本激活
  storage/         SQLx 仓储、事务和产物接口
  connectors/      模型与私有 Agent 适配
  workflow/        DAG 校验、任务领取与恢复
  evaluation/      规则评分、模型评分与聚合
  scripts/         受控脚本契约与进程通信
  bin/             服务与独立执行进程入口
migrations/        数据库迁移
tests/             契约与端到端验证
```

数据访问不进入 HTTP handler，提示词激活不进入评分器；取消、预算和持久化状态由应用层协调。后续需要独立发布 Worker 或复用领域库时再拆成 Cargo workspace。

## 7. 依赖与环境准备顺序

1. 以现有 Rust 1.98.1 为初始验证工具链，创建工程时固定工具链并提交应用的 Cargo.lock。
2. 在独立技术验证中编译 Axum、Tokio、SQLx/SQLite 和 reqwest，并测试本地 HTTP 与数据库事务。本轮尚未执行第三方依赖构建。
3. 根据所选版本核对 TLS 后端与原生构建依赖；当前 PATH 未发现 CMake，不应假设所有 rustls 密码后端都无额外构建要求。
4. 完成最小持久化任务的重启恢复和取消验证，再接入真实 Agent；模型凭据在实施阶段单独配置。
5. 确定团队部署需求后再安装 PostgreSQL 或容器环境，避免把 Docker/WSL 作为当前 Windows 开发的前置条件。

本轮查阅的 Axum 官方文档显示 0.8.9，可作为开始选型时的参考。依赖具体版本在技术验证时统一锁定，以真实可构建组合为准，不直接用文档查询结果代替兼容性测试。
