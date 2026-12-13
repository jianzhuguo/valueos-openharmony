//! OpenHarmony implementations of the valueos-core integration contract.
//!
//! Two integration points:
//! - [`AbilityTaskSource`] — sample Ability/QoS records into `TaskContext`
//! - [`OhosKernelBackend`] — apply `ScheduleDecision` through OHOS kernel hooks
//!
//! The in-memory paths below are fully functional for tests and off-device
//! development. Real device bring-up replaces the feed/sink bodies with
//! ability-manager IPC and LiteOS-M scheduler hooks (marked TODO).

use std::collections::HashMap;

use valueos_core::backend::{BackendError, ScheduleBackend, TaskId, TaskSource};
use valueos_core::types::{ScheduleDecision, TaskContext};

use crate::types::{AbilityRecord, KernelPolicyAction, QosLevel};

/// Samples Ability/QoS state from the OpenHarmony system into core types.
///
/// Feed records via [`AbilityTaskSource::push_record`] (or attach a live
/// source later). `sample` returns the latest state per pid.
#[derive(Default)]
pub struct AbilityTaskSource {
    feed: Vec<AbilityRecord>,
    cache: HashMap<u32, TaskContext>,
}

impl AbilityTaskSource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inject one observation (skeleton stand-in for IPC / trace feed).
    pub fn push_record(&mut self, record: AbilityRecord) {
        self.feed.push(record);
    }

    /// Replace the whole feed (used by tests and batch loaders).
    pub fn extend<I: IntoIterator<Item = AbilityRecord>>(&mut self, records: I) {
        self.feed.extend(records);
    }

    pub fn tracked_tasks(&self) -> usize {
        self.cache.len()
    }

    /// TODO(ohos): attach to the ability manager / QoS notification stream.
    pub fn attach_system_feed(&mut self) -> Result<(), BackendError> {
        Err(BackendError::Unavailable(
            "OHOS ability-manager IPC not wired in skeleton build".into(),
        ))
    }

    fn drain_feed(&mut self) {
        for record in self.feed.drain(..) {
            let ctx = record.to_task_context();
            self.cache.insert(record.pid, ctx);
        }
    }
}

impl TaskSource for AbilityTaskSource {
    fn sample(&mut self) -> Result<Vec<TaskContext>, BackendError> {
        self.drain_feed();
        Ok(self.cache.values().cloned().collect())
    }
}

/// Applies core scheduling decisions through OpenHarmony kernel hooks.
///
/// Actions accumulate in memory and can be handed to the kernel policy
/// layer via [`OhosKernelBackend::take_actions`]. On device, a sink writes
/// them into LiteOS-M / OHOS scheduler state (TODO).
#[derive(Default)]
pub struct OhosKernelBackend {
    actions: Vec<KernelPolicyAction>,
    /// task_id → score scaled by 10000
    scores: HashMap<u32, u64>,
}

impl OhosKernelBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drain pending policy actions (for a kernel-hook writer).
    pub fn take_actions(&mut self) -> Vec<KernelPolicyAction> {
        std::mem::take(&mut self.actions)
    }

    pub fn pending_actions(&self) -> usize {
        self.actions.len()
    }

    pub fn score_for(&self, pid: u32) -> Option<u64> {
        self.scores.get(&pid).copied()
    }

    pub fn pending_scores(&self) -> usize {
        self.scores.len()
    }

    /// TODO(ohos): write actions into the LiteOS-M / OHOS scheduler hook.
    pub fn flush_to_kernel(&mut self) -> Result<(), BackendError> {
        if self.actions.is_empty() {
            return Ok(());
        }
        Err(BackendError::Unavailable(format!(
            "OHOS kernel hook not wired in skeleton build ({} actions pending)",
            self.actions.len()
        )))
    }
}

impl ScheduleBackend for OhosKernelBackend {
    fn apply(&mut self, decision: &ScheduleDecision) -> Result<(), BackendError> {
        let pid = parse_pid(&decision.task_id)?;
        self.actions.push(KernelPolicyAction {
            pid,
            priority: priority_to_u8(decision.priority),
            slice_us: decision.time_slice_ms.unwrap_or(10).saturating_mul(1000),
            density_x10000: (decision.density.clamp(0.0, 1.0) * 10000.0) as u32,
        });
        Ok(())
    }

    fn refresh_scores(&mut self, scores: &[(TaskId, f64)]) -> Result<(), BackendError> {
        for (task_id, score) in scores {
            let pid = parse_pid(task_id)?;
            let scaled = (score.clamp(0.0, 1.0) * 10000.0) as u64;
            self.scores.insert(pid, scaled);
        }
        Ok(())
    }
}

fn parse_pid(task_id: &str) -> Result<u32, BackendError> {
    task_id
        .parse::<u32>()
        .map_err(|_| BackendError::Apply(format!("task_id '{}' is not a pid", task_id)))
}

fn priority_to_u8(p: valueos_core::types::Priority) -> u8 {
    use valueos_core::types::Priority;
    match p {
        Priority::Critical => 0,
        Priority::High => 1,
        Priority::Medium => 2,
        Priority::Low => 3,
        Priority::Background => 4,
    }
}

/// Convenience: build a synthetic ability record for tests and demos.
pub fn demo_record(pid: u32, name: &str, qos: QosLevel) -> AbilityRecord {
    AbilityRecord {
        pid,
        name: name.to_string(),
        qos,
        cpu_usage: 0.3,
        memory_usage: 0.2,
        io_wait: 0.1,
        runtime_secs: 30.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use valueos_core::types::{Priority, ValueVector};

    fn decision(task_id: &str, priority: Priority, density: f64) -> ScheduleDecision {
        ScheduleDecision {
            task_id: task_id.into(),
            priority,
            density,
            value_vector: ValueVector::new(),
            time_slice_ms: Some(12),
            cpu_affinity: None,
        }
    }

    #[test]
    fn task_source_samples_ability_records() {
        let mut source = AbilityTaskSource::new();
        source.extend([
            demo_record(10, "entry", QosLevel::High),
            demo_record(11, "backup", QosLevel::Background),
        ]);

        let tasks = source.sample().unwrap();
        assert_eq!(tasks.len(), 2);
        assert_eq!(source.tracked_tasks(), 2);

        let entry = tasks.iter().find(|t| t.pid == 10).unwrap();
        assert_eq!(entry.task_type, "interactive");
        assert_eq!(entry.task_id, "10");
    }

    #[test]
    fn task_source_is_object_safe() {
        let mut source: Box<dyn TaskSource> = Box::new(AbilityTaskSource::new());
        assert!(source.sample().unwrap().is_empty());
    }

    #[test]
    fn apply_records_policy_action_without_rescoring() {
        let mut backend = OhosKernelBackend::new();
        backend
            .apply(&decision("77", Priority::High, 0.66))
            .unwrap();

        let actions = backend.take_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].pid, 77);
        assert_eq!(actions[0].priority, 1);
        assert_eq!(actions[0].slice_us, 12_000);
        assert_eq!(actions[0].density_x10000, 6600);
        assert_eq!(backend.pending_actions(), 0);
    }

    #[test]
    fn refresh_scores_scales_and_stores() {
        let mut backend = OhosKernelBackend::new();
        backend
            .refresh_scores(&[(TaskId::from("3"), 0.25), (TaskId::from("4"), 1.0)])
            .unwrap();

        assert_eq!(backend.score_for(3), Some(2500));
        assert_eq!(backend.score_for(4), Some(10000));
    }

    #[test]
    fn apply_rejects_non_pid_task_id() {
        let mut backend = OhosKernelBackend::new();
        let err = backend
            .apply(&decision("ability-entry", Priority::Low, 0.2))
            .unwrap_err();
        assert!(matches!(err, BackendError::Apply(_)));
    }

    #[test]
    fn schedule_backend_is_object_safe() {
        let mut backend: Box<dyn ScheduleBackend> = Box::new(OhosKernelBackend::new());
        backend
            .apply(&decision("1", Priority::Critical, 0.95))
            .unwrap();
        backend
            .refresh_scores(&[(TaskId::from("1"), 0.95)])
            .unwrap();
    }

    #[test]
    fn sample_to_apply_round_trip() {
        let mut source = AbilityTaskSource::new();
        source.push_record(demo_record(42, "camera", QosLevel::Critical));

        let tasks = source.sample().unwrap();
        let mut backend = OhosKernelBackend::new();
        for t in &tasks {
            backend
                .apply(&decision(&t.task_id, Priority::Critical, 0.9))
                .unwrap();
        }

        let actions = backend.take_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].pid, 42);
    }

    #[test]
    fn qos_maps_to_core_priority() {
        assert_eq!(QosLevel::Critical.to_core_priority(), Priority::Critical);
        assert_eq!(
            QosLevel::Background.to_core_priority(),
            Priority::Background
        );
    }
}
