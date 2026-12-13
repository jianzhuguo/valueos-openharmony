//! OpenHarmony-facing task records.
//!
//! These mirror the shape of Ability / QoS information the OHOS system
//! exposes. A production build would decode these from IPC (e.g. the
//! ability manager) or kernel trace buffers; the structs below are the
//! portable intermediate form.

use serde::{Deserialize, Serialize};
use valueos_core::embodied::{EmbodiedMeta, TaskClass};

/// QoS level as defined by the OpenHarmony scheduling framework.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QosLevel {
    /// Critical / realtime foreground
    Critical,
    /// Interactive / visible
    High,
    /// Perceptible
    Medium,
    /// Background
    Low,
    /// Deep background / idle
    Background,
}

impl QosLevel {
    /// Map to the core priority scale (0 = Critical … 4 = Background).
    pub fn to_core_priority(self) -> valueos_core::types::Priority {
        use valueos_core::types::Priority;
        match self {
            Self::Critical => Priority::Critical,
            Self::High => Priority::High,
            Self::Medium => Priority::Medium,
            Self::Low => Priority::Low,
            Self::Background => Priority::Background,
        }
    }
}

/// One Ability/task observation from the OHOS side.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbilityRecord {
    /// Process id (OHOS pid)
    pub pid: u32,
    /// Human-readable ability or process name
    pub name: String,
    /// QoS level assigned by the system
    pub qos: QosLevel,
    /// Recent CPU usage in [0, 1]
    pub cpu_usage: f64,
    /// Recent memory pressure in [0, 1]
    pub memory_usage: f64,
    /// Recent I/O wait ratio in [0, 1]
    pub io_wait: f64,
    /// Seconds since the ability started
    pub runtime_secs: f64,
    /// 具身任务类别（架构草案 §2.1）
    pub task_class: TaskClass,
    /// 具身打分元数据（周期/松弛/目标归因/保鲜期，架构草案 §2.2）
    pub meta: EmbodiedMeta,
}

impl AbilityRecord {
    /// Normalize into a core [`TaskContext`](valueos_core::types::TaskContext).
    ///
    /// `task_type` 携带任务类别标签（具身打分按类别归因），`features`
    /// 携带 [`EmbodiedMeta`]。
    pub fn to_task_context(&self) -> valueos_core::types::TaskContext {
        valueos_core::types::TaskContext {
            task_id: self.pid.to_string(),
            task_type: self.task_class.as_str().to_string(),
            pid: self.pid,
            ppid: 0,
            command: self.name.clone(),
            cpu_usage: self.cpu_usage.clamp(0.0, 1.0),
            memory_usage: self.memory_usage.clamp(0.0, 1.0),
            io_wait: self.io_wait.clamp(0.0, 1.0),
            runtime: self.runtime_secs.max(0.0),
            user_id: None,
            features: self.meta.to_features(),
        }
    }

    /// 设置任务类别。
    pub fn with_class(mut self, class: TaskClass) -> Self {
        self.task_class = class;
        self
    }

    /// 设置打分元数据。
    pub fn with_meta(mut self, meta: EmbodiedMeta) -> Self {
        self.meta = meta;
        self
    }
}

/// Pending kernel-side policy action produced from a core decision.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct KernelPolicyAction {
    /// Target pid
    pub pid: u32,
    /// Priority on the core scale (0 = Critical … 4 = Background)
    pub priority: u8,
    /// Time slice in microseconds
    pub slice_us: u64,
    /// Density scaled by 10000
    pub density_x10000: u32,
}
