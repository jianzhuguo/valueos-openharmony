# valueos-ohos

OpenHarmony / LiteOS-M adapter for [ValueOS](https://github.com/jianzhuguo/valueos).

## Components

- `types` — Ability/QoS records and kernel policy actions
- `backend` — `AbilityTaskSource` (TaskSource) and `OhosKernelBackend` (ScheduleBackend)

## Contract

Implements `valueos_core::backend`:

| Trait | Type | Maps from / to |
|-------|------|----------------|
| `TaskSource` | `AbilityTaskSource` | AbilityRecord → `TaskContext` |
| `ScheduleBackend` | `OhosKernelBackend` | `ScheduleDecision` → `KernelPolicyAction` |

## Skeleton hooks

- `AbilityTaskSource::attach_system_feed` — TODO: ability-manager IPC
- `OhosKernelBackend::flush_to_kernel` — TODO: LiteOS-M scheduler hook

License: Apache-2.0
