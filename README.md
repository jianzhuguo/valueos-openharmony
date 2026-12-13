# ValueOS OpenHarmony Adapter

> OpenHarmony / LiteOS-M kernel policy layer for [ValueOS](https://github.com/jianzhuguo/valueos).

[![CI](https://github.com/jianzhuguo/valueos-openharmony/actions/workflows/ci.yml/badge.svg)](https://github.com/jianzhuguo/valueos-openharmony/actions)
[![License](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE)

## What is this repo?

This repository is the **OpenHarmony adapter** in the ValueOS multi-OS layout:

| Repo | Role |
|------|------|
| [valueos](https://github.com/jianzhuguo/valueos) | Value engine: `D = V / (R + ε)`, ONNX model, decision pipeline |
| [valueos-openeuler](https://github.com/jianzhuguo/valueos-openeuler) | Linux / openEuler kernel policy (eBPF + SCHED_EXT) |
| **valueos-openharmony** (this repo) | OpenHarmony / LiteOS-M kernel policy |

Per the [multi-OS architecture](https://github.com/jianzhuguo/valueos/blob/main/docs/architecture.md):

- **In-kernel**: policy execution (priority, time slice, preemption) via OHOS / LiteOS-M scheduler hooks.
- **Userspace**: ONNX inference stays in core; this repo feeds precomputed scores into kernel-side policy tables.

Scoring (`ValueAssessor`, density formula, priority semantics) **must not be reimplemented here**. Adapters only sample → call core → write back to the kernel.

## Crates

| Crate | Description |
|-------|-------------|
| `valueos-ohos` | Ability/QoS sampling (`TaskSource`) and kernel policy hooks (`ScheduleBackend`) |

### Integration surface

```rust
// Sample Ability/QoS records into core types
pub struct AbilityTaskSource; // impl TaskSource

// Apply core decisions through OHOS kernel hooks
pub struct OhosKernelBackend; // impl ScheduleBackend
```

## Status

Aligned with the core contract and `ValueOSRuntime`. In-memory paths are tested and usable off-device.

| Piece | State |
|-------|-------|
| `TaskSource` / `ScheduleBackend` impls | Done (in-memory) |
| `attach_system_feed` | Done — mock ability-manager (`MockAbilityManager`) |
| `flush_to_kernel` | Done — mock kernel hook (`MockKernelHook`) |
| Ability-manager IPC feed | TODO — replace mock with real IPC |
| LiteOS-M scheduler hook sink | TODO — replace mock with real hook |
| Board bring-up | TODO |
| `ValueOSRuntime` wiring | Same loop as Linux — sample → decide → apply |

LiteOS-M is **not Linux**: this is a separate kernel port from `valueos-openeuler`, not a config flag.

## Sample data (mock pipeline)

`MockAbilityManager::demo()` seeds two abilities:

| pid | name | QoS | cpu | memory | io_wait |
|-----|------|-----|-----|--------|---------|
| 2001 | mock:entry | High | 0.4 | 0.2 | 0.05 |
| 2002 | mock:background | Background | 0.05 | 0.1 | 0.4 |

QoS maps to the core priority scale via `QosLevel::to_core_priority`
(Critical→0 … Background→4).

The test `full_pipeline_mock_system_to_kernel` runs sample → apply → flush
with a **fixed** `Priority::Medium` (2), `density=0.5`, `slice=12ms` for
every task — it checks plumbing, not scoring. What `MockKernelHook` records
for that run:

| pid | policy action recorded |
|-----|------------------------|
| 2001 | priority=2, slice=12000us, density=5000 |
| 2002 | priority=2, slice=12000us, density=5000 |

`MockKernelHook` also stores score-table snapshots per flush, so off-device
runs are fully inspectable.

## Build

```bash
cargo build --workspace
cargo test --workspace
```

## Relationship to core

```toml
[dependencies]
valueos-core = { git = "https://github.com/jianzhuguo/valueos" }
```

## License

Apache License 2.0 — see [LICENSE](LICENSE) for details.
