//! OpenHarmony / LiteOS-M adapter for ValueOS.
//!
//! Implements the valueos-core integration contract:
//! [`valueos_core::backend::TaskSource`] samples Ability / QoS records into
//! [`TaskContext`]; [`valueos_core::backend::ScheduleBackend`] applies core
//! decisions through OHOS scheduling hooks.
//!
//! Scoring (`ValueAssessor`, density formula, priority semantics) is **not**
//! reimplemented here — it lives only in `valueos-core` / `valueos-model`.

pub mod backend;
pub mod types;
