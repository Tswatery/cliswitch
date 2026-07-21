# Rust 并行历史 Provider 迁移设计

## 目标

让 `chistory` 在切换 provider 后快速恢复历史对话。优化范围只包含 rollout 文件中的
`session_meta.model_provider` 迁移；认证、配置、时间戳修复和 Codex 启动仍由现有 Python
入口管理。

## 架构

Python 从 SQLite 读取可恢复线程，并优先筛选 `model_provider` 与目标 provider 不一致的
线程。没有候选线程时直接跳过 rollout 文件扫描。存在候选线程且 Rust release 二进制可用
时，Python 写入临时 JSONL manifest，并调用 Rust helper；否则回退到现有 Python 实现。

Rust helper 使用固定大小线程池并行处理不同 rollout 文件，默认 4 个 worker。每个 worker
只解析首个非空 JSONL 事件，校验 thread id、source 和 `session_meta`，需要更新时再以临时
文件加原子替换的方式重写完整文件，同时保留权限和访问/修改时间。处理过程输出完成数量、
总数和累计字节数。

## 一致性与失败处理

Rust 在开始写入前完成所有候选文件的校验。写入阶段任一任务失败时，使用保存的原始首行
并行回滚已经替换的文件；Rust 成功退出后，Python 才在单个 SQLite 事务中更新 provider。
Python 在写文件前保留数据库备份和原始 provider 映射，延续当前可恢复语义。

活跃会话可能同时写 rollout。Rust 在原子替换前比较源文件的大小和修改时间；发生变化时
停止并回滚，提示用户关闭对应会话后重试。

## 构建与测试

Rust crate 位于 `codex/history-sync-rs/`，安装脚本在检测到 Cargo 后执行 release 构建。
缺少 Cargo 或构建产物时 Python 自动回退，不影响 `chistory` 可用性。Rust 单测覆盖解析、
原子重写和失败校验；Python 单测覆盖候选筛选、helper 调用和回退路径。
