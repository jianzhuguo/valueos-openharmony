//! OpenHarmony-facing task records.
//!
//! These mirror the shape of Ability / QoS information the OHOS system
//! exposes. A production build would decode these from IPC (e.g. the
//! ability manager) or kernel trace buffers; the structs below are the
//! portable intermediate form.

use serde::{Deserialize, Serialize};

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
}

impl AbilityRecord {
    /// Normalize into a core [`TaskContext`](valueos_core::types::TaskContext).
    pub fn to_task_context(&self) -> valueos_core::types::TaskContext {
        valueos_core::types::TaskContext {
            task_id: self.pid.to_string(),
            task_type: qos_task_type(self.qos),
            pid: self.pid,
            ppid: 0,
            command: self.name.clone(),
            cpu_usage: self.cpu_usage.clamp(0.0, 1.0),
            memory_usage: self.memory_usage.clamp(0.0, 1.0),
            io_wait: self.io_wait.clamp(0.0, 1.0),
            runtime: self.runtime_secs.max(0.0),
            user_id: None,
            features: std::collections::HashMap::new(),
        }
    }
}

fn qos_task_type(qos: QosLevel) -> String {
    match qos {
        QosLevel::Critical | QosLevel::High => "interactive".to_string(),
        QosLevel::Medium => "user".to_string(),
        QosLevel::Low | QosLevel::Background => "background".to_string(),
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
