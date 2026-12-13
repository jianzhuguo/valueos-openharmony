//! OpenHarmony implementations of the valueos-core integration contract.
//!
//! Two integration points:
//! - [`AbilityTaskSource`] — sample Ability/QoS records into `TaskContext`
//! - [`OhosKernelBackend`] — apply `ScheduleDecision` through OHOS kernel hooks
//!
//! Off-device, both hooks run against mocks ([`MockAbilityManager`],
//! [`MockKernelHook`]) so the pipeline is testable without a board. Real
//! device bring-up swaps those mocks for ability-manager IPC and the
//! LiteOS-M scheduler hook.

use std::collections::{HashMap, VecDeque};

use valueos_core::backend::{BackendError, ScheduleBackend, TaskId, TaskSource};
use valueos_core::types::{ScheduleDecision, TaskContext};

use crate::types::{AbilityRecord, KernelPolicyAction, QosLevel};
use valueos_core::embodied::{EmbodiedMeta, TaskClass};

/// Off-device stand-in for the OHOS ability manager / QoS stream.
///
/// Holds a queue of [`AbilityRecord`]s that [`AbilityTaskSource::sample`]
/// drains on each tick, mimicking asynchronous IPC delivery.
#[derive(Debug, Default)]
pub struct MockAbilityManager {
    queue: VecDeque<AbilityRecord>,
    /// How many times the feed was attached to a task source.
    attach_count: u32,
    /// How many records have been drained by a task source.
    drained: u64,
}

impl MockAbilityManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// A small deterministic feed for demos and tests.
    pub fn demo() -> Self {
        let mut mock = Self::new();
        mock.enqueue(AbilityRecord {
            pid: 2001,
            name: "mock:entry".into(),
            qos: QosLevel::High,
            cpu_usage: 0.4,
            memory_usage: 0.2,
            io_wait: 0.05,
            runtime_secs: 12.0,
            task_class: TaskClass::Interaction,
            meta: EmbodiedMeta::default(),
        });
        mock.enqueue(AbilityRecord {
            pid: 2002,
            name: "mock:background".into(),
            qos: QosLevel::Background,
            cpu_usage: 0.05,
            memory_usage: 0.1,
            io_wait: 0.4,
            runtime_secs: 600.0,
            task_class: TaskClass::System,
            meta: EmbodiedMeta::default(),
        });
        mock
    }

    /// Queue one observation, as if pushed by the ability manager.
    pub fn enqueue(&mut self, record: AbilityRecord) {
        self.queue.push_back(record);
    }

    pub fn pending(&self) -> usize {
        self.queue.len()
    }

    pub fn attach_count(&self) -> u32 {
        self.attach_count
    }

    pub fn drained_count(&self) -> u64 {
        self.drained
    }

    fn on_attach(&mut self) {
        self.attach_count += 1;
    }

    fn drain_all(&mut self) -> Vec<AbilityRecord> {
        let records: Vec<_> = self.queue.drain(..).collect();
        self.drained += records.len() as u64;
        records
    }
}

/// Samples Ability/QoS state from the OpenHarmony system into core types.
///
/// Feed records via [`AbilityTaskSource::push_record`], or
/// [`AbilityTaskSource::attach_system_feed`] to use a mock system feed.
/// `sample` returns the latest state per pid.
#[derive(Default)]
pub struct AbilityTaskSource {
    feed: Vec<AbilityRecord>,
    cache: HashMap<u32, TaskContext>,
    system: Option<MockAbilityManager>,
}

impl AbilityTaskSource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inject one observation (manual / test feed).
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

    /// True once [`Self::attach_system_feed`] has succeeded.
    pub fn system_attached(&self) -> bool {
        self.system.is_some()
    }

    /// Borrow the attached mock system feed (for assertions in tests).
    pub fn system_feed(&self) -> Option<&MockAbilityManager> {
        self.system.as_ref()
    }

    /// Mutably borrow the attached mock feed (push more records mid-stream).
    pub fn system_feed_mut(&mut self) -> Option<&mut MockAbilityManager> {
        self.system.as_mut()
    }

    /// Attach the mock ability-manager feed.
    ///
    /// On device this becomes a real IPC subscription; off-device it uses
    /// [`MockAbilityManager::demo`] so `sample` produces tasks immediately.
    pub fn attach_system_feed(&mut self) -> Result<(), BackendError> {
        self.attach_system_feed_with(MockAbilityManager::demo())
    }

    /// Attach a caller-supplied mock feed (custom scenarios / tests).
    pub fn attach_system_feed_with(
        &mut self,
        mut manager: MockAbilityManager,
    ) -> Result<(), BackendError> {
        manager.on_attach();
        self.system = Some(manager);
        tracing::debug!("mock ability-manager feed attached");
        Ok(())
    }

    fn drain_feed(&mut self) {
        if let Some(system) = self.system.as_mut() {
            self.feed.extend(system.drain_all());
        }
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

/// Off-device stand-in for the LiteOS-M scheduler hook.
///
/// Records every action and score table a real kernel write would have
/// applied, so tests can assert the exact policy traffic.
#[derive(Debug, Default)]
pub struct MockKernelHook {
    applied: Vec<KernelPolicyAction>,
    score_tables: Vec<HashMap<u32, u64>>,
    flush_count: u32,
}

impl MockKernelHook {
    pub fn new() -> Self {
        Self::default()
    }

    /// All actions written across every flush, in order.
    pub fn applied_actions(&self) -> &[KernelPolicyAction] {
        &self.applied
    }

    /// Score-table snapshots written by [`ScheduleBackend::refresh_scores`]
    /// at each flush (later entries overwrite earlier scores per pid).
    pub fn score_tables(&self) -> &[HashMap<u32, u64>] {
        &self.score_tables
    }

    pub fn flush_count(&self) -> u32 {
        self.flush_count
    }

    /// Latest score written for `pid` after the most recent flush.
    pub fn latest_score(&self, pid: u32) -> Option<u64> {
        self.score_tables
            .iter()
            .rev()
            .find_map(|table| table.get(&pid).copied())
    }

    fn absorb(&mut self, actions: Vec<KernelPolicyAction>, scores: &HashMap<u32, u64>) {
        self.applied.extend(actions);
        self.score_tables.push(scores.clone());
        self.flush_count += 1;
    }
}

/// Applies core scheduling decisions through OpenHarmony kernel hooks.
///
/// Actions accumulate in memory and are written to [`MockKernelHook`] on
/// [`Self::flush_to_kernel`]. On device the same flush path targets the
/// LiteOS-M scheduler hook instead of the mock.
#[derive(Default)]
pub struct OhosKernelBackend {
    actions: Vec<KernelPolicyAction>,
    /// task_id → score scaled by 10000
    scores: HashMap<u32, u64>,
    kernel: MockKernelHook,
}

impl OhosKernelBackend {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drain pending policy actions (for a custom kernel-hook writer).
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

    /// Borrow the mock kernel log (for assertions in tests).
    pub fn kernel_hook(&self) -> &MockKernelHook {
        &self.kernel
    }

    /// Write pending actions and the current score table into the kernel
    /// hook. Off-device this targets [`MockKernelHook`].
    pub fn flush_to_kernel(&mut self) -> Result<(), BackendError> {
        let actions = std::mem::take(&mut self.actions);
        self.kernel.absorb(actions, &self.scores);
        tracing::debug!(
            "flushed policy to mock kernel hook (flush #{})",
            self.kernel.flush_count()
        );
        Ok(())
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
        task_class: TaskClass::Interaction,
        meta: EmbodiedMeta::default(),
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
        assert_eq!(entry.task_type, "interaction");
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

    #[test]
    fn attach_system_feed_seeds_mock_demo_tasks() {
        let mut source = AbilityTaskSource::new();
        assert!(!source.system_attached());

        source.attach_system_feed().unwrap();
        assert!(source.system_attached());

        let tasks = source.sample().unwrap();
        assert_eq!(tasks.len(), 2);
        assert!(tasks.iter().any(|t| t.pid == 2001));
        assert!(tasks.iter().any(|t| t.pid == 2002));

        let feed = source.system_feed().unwrap();
        assert_eq!(feed.attach_count(), 1);
        assert_eq!(feed.pending(), 0);
        assert_eq!(feed.drained_count(), 2);
    }

    #[test]
    fn attach_system_feed_with_custom_manager() {
        let mut manager = MockAbilityManager::new();
        manager.enqueue(demo_record(9, "map", QosLevel::High));

        let mut source = AbilityTaskSource::new();
        source.attach_system_feed_with(manager).unwrap();

        let tasks = source.sample().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].pid, 9);
        assert_eq!(source.system_feed().unwrap().drained_count(), 1);
    }

    #[test]
    fn attach_system_feed_drains_incrementally() {
        let mut manager = MockAbilityManager::new();
        manager.enqueue(demo_record(1, "first", QosLevel::Medium));

        let mut source = AbilityTaskSource::new();
        source.attach_system_feed_with(manager).unwrap();

        assert_eq!(source.sample().unwrap().len(), 1);

        // new records pushed into the attached mock appear next tick
        source
            .system_feed_mut()
            .expect("feed attached")
            .enqueue(demo_record(2, "second", QosLevel::Low));
        assert_eq!(source.sample().unwrap().len(), 2);
    }

    #[test]
    fn flush_to_kernel_records_actions_and_scores() {
        let mut backend = OhosKernelBackend::new();
        backend.apply(&decision("8", Priority::High, 0.8)).unwrap();
        backend.refresh_scores(&[(TaskId::from("8"), 0.8)]).unwrap();

        backend.flush_to_kernel().unwrap();

        // pending buffers cleared, mock kernel log holds the traffic
        assert_eq!(backend.pending_actions(), 0);
        let hook = backend.kernel_hook();
        assert_eq!(hook.flush_count(), 1);
        assert_eq!(hook.applied_actions().len(), 1);
        assert_eq!(hook.applied_actions()[0].pid, 8);
        assert_eq!(hook.applied_actions()[0].density_x10000, 8000);
        assert_eq!(hook.latest_score(8), Some(8000));
    }

    #[test]
    fn flush_to_kernel_with_no_actions_is_ok() {
        let mut backend = OhosKernelBackend::new();
        backend.flush_to_kernel().unwrap();
        assert_eq!(backend.kernel_hook().flush_count(), 1);
        assert!(backend.kernel_hook().applied_actions().is_empty());
    }

    #[test]
    fn flush_to_kernel_accumulates_across_rounds() {
        let mut backend = OhosKernelBackend::new();

        backend
            .apply(&decision("1", Priority::Critical, 0.9))
            .unwrap();
        backend.flush_to_kernel().unwrap();

        backend.apply(&decision("2", Priority::Low, 0.3)).unwrap();
        backend
            .refresh_scores(&[(TaskId::from("1"), 0.9), (TaskId::from("2"), 0.3)])
            .unwrap();
        backend.flush_to_kernel().unwrap();

        let hook = backend.kernel_hook();
        assert_eq!(hook.flush_count(), 2);
        assert_eq!(hook.applied_actions().len(), 2);
        assert_eq!(hook.score_tables().len(), 2);
        // later table wins for pid 1
        assert_eq!(hook.latest_score(1), Some(9000));
        assert_eq!(hook.latest_score(2), Some(3000));
    }

    #[test]
    fn full_pipeline_mock_system_to_kernel() {
        let mut source = AbilityTaskSource::new();
        source.attach_system_feed().unwrap();

        let mut backend = OhosKernelBackend::new();
        let tasks = source.sample().unwrap();
        for t in &tasks {
            backend
                .apply(&decision(&t.task_id, Priority::Medium, 0.5))
                .unwrap();
        }
        backend.flush_to_kernel().unwrap();

        let hook = backend.kernel_hook();
        assert_eq!(hook.applied_actions().len(), 2);
        assert!(hook.applied_actions().iter().any(|a| a.pid == 2001));
        assert!(hook.applied_actions().iter().any(|a| a.pid == 2002));
    }
}
