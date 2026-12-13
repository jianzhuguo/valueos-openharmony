//! P0 具身智能算例：模式切换下的价值重排（架构草案 §3.4）。
//!
//! 运行：`cargo run -p valueos-ohos --example embodied_p0`
//!
//! 五个具身任务（伺服/抓取规划/SLAM/语音/遥测）经 AbilityRecord → TaskContext
//! → EmbodiedAssessor(U/I/E/F) → DensityCalculator → PriorityScheduler 决策，
//! 分别输出 manipulation 与 interaction 模式下的对照表，并展示模式切换后的
//! 优先级重排（语音登顶、抓取/遥测按 mode_mask 摘除）。

use valueos_core::density::{DensityCalculator, ResourceWeights};
use valueos_core::embodied::{
    gate_for, EmbodiedAssessor, EmbodiedMeta, Gate, RobotMode, TaskClass,
};
use valueos_core::priority::PriorityScheduler;
use valueos_core::types::Priority;
use valueos_core::value::ValueAssessor;
use valueos_ohos::types::{AbilityRecord, QosLevel};

/// 算例工作负载（架构草案 §3.4 的五任务）。
fn workload() -> Vec<AbilityRecord> {
    vec![
        AbilityRecord {
            pid: 3001,
            name: "joint-servo-r".into(),
            qos: QosLevel::Critical,
            cpu_usage: 0.30,
            memory_usage: 0.05,
            io_wait: 0.05,
            runtime_secs: 42.0,
            task_class: TaskClass::Control,
            meta: EmbodiedMeta {
                wcet_us: 100.0,
                slack_us: 10.0,
                age_ms: 1.0,
                freshness_half_life_ms: Some(5.0),
                goal_weight: Some(0.90),
                experience_weight: Some(0.20),
                criticality: None,
                energy: 0.20,
                thermal: 0.20,
            },
        },
        AbilityRecord {
            pid: 3002,
            name: "grasp-planner".into(),
            qos: QosLevel::High,
            cpu_usage: 0.60,
            memory_usage: 0.20,
            io_wait: 0.10,
            runtime_secs: 8.0,
            task_class: TaskClass::Planning,
            meta: EmbodiedMeta {
                wcet_us: 100.0,
                slack_us: 80.0,
                age_ms: 5.0,
                freshness_half_life_ms: Some(10.0),
                goal_weight: Some(0.95),
                experience_weight: Some(0.15),
                criticality: None,
                energy: 0.30,
                thermal: 0.25,
            },
        },
        AbilityRecord {
            pid: 3003,
            name: "slam-frontend".into(),
            qos: QosLevel::High,
            cpu_usage: 0.55,
            memory_usage: 0.35,
            io_wait: 0.30,
            runtime_secs: 60.0,
            task_class: TaskClass::Perception,
            meta: EmbodiedMeta {
                wcet_us: 100.0,
                slack_us: 100.0,
                age_ms: 10.0,
                freshness_half_life_ms: Some(33.0),
                goal_weight: Some(0.70),
                experience_weight: Some(0.10),
                criticality: None,
                energy: 0.35,
                thermal: 0.30,
            },
        },
        AbilityRecord {
            pid: 3004,
            name: "voice-assistant".into(),
            qos: QosLevel::Medium,
            cpu_usage: 0.30,
            memory_usage: 0.15,
            io_wait: 0.10,
            runtime_secs: 3.0,
            task_class: TaskClass::Interaction,
            meta: EmbodiedMeta {
                wcet_us: 100.0,
                slack_us: 130.0,
                age_ms: 100.0,
                freshness_half_life_ms: Some(100.0),
                goal_weight: Some(0.30),
                experience_weight: Some(0.90),
                criticality: None,
                energy: 0.15,
                thermal: 0.10,
            },
        },
        AbilityRecord {
            pid: 3005,
            name: "telemetry-uploader".into(),
            qos: QosLevel::Background,
            cpu_usage: 0.10,
            memory_usage: 0.10,
            io_wait: 0.50,
            runtime_secs: 600.0,
            task_class: TaskClass::System,
            meta: EmbodiedMeta {
                wcet_us: 100.0,
                slack_us: 900.0,
                age_ms: 1000.0,
                freshness_half_life_ms: Some(10000.0),
                goal_weight: Some(0.05),
                experience_weight: Some(0.02),
                criticality: None,
                energy: 0.20,
                thermal: 0.10,
            },
        },
    ]
}

struct Row {
    name: String,
    class: TaskClass,
    gate: Gate,
    masked: bool,
    u: f64,
    i: f64,
    e: f64,
    f: f64,
    v: f64,
    d: f64,
    priority: Priority,
}

fn evaluate(mode: RobotMode, records: &[AbilityRecord]) -> Vec<Row> {
    let assessor = EmbodiedAssessor::new();
    let density = DensityCalculator::new().with_weights(ResourceWeights::embodied());
    let decider = PriorityScheduler::new();
    let weights = mode.weights().to_map();

    let mut rows: Vec<Row> = records
        .iter()
        .map(|record| {
            let task = record.to_task_context();
            let vv = assessor.assess(&task);
            let v = vv.composite_score(&weights);
            let d = density.calculate(&vv, &task, &weights);
            let decision = decider.decide(&task, vv, d);
            let meta = EmbodiedMeta::from_task(&task);
            Row {
                name: record.name.clone(),
                class: record.task_class,
                gate: gate_for(record.task_class, record.meta.criticality),
                masked: !mode.includes(record.task_class),
                u: EmbodiedAssessor::urgency(&meta),
                i: EmbodiedAssessor::importance(&meta, record.task_class),
                e: EmbodiedAssessor::experience(&meta, record.task_class),
                f: EmbodiedAssessor::freshness(&meta),
                v,
                d,
                priority: decision.priority,
            }
        })
        .collect();

    rows.sort_by(|a, b| b.d.partial_cmp(&a.d).unwrap_or(std::cmp::Ordering::Equal));
    rows
}

fn print_table(mode: RobotMode, rows: &[Row]) {
    let (task, class, gate) = ("task", "class", "gate");
    let (u, i, e, f, v, d) = ("U", "I", "E", "F", "V", "D");
    let (priority, state) = ("priority", "state");
    println!("== {mode:?} (weights {:?}) ==", mode.weights());
    println!(
        "{task:<20} {class:<11} {gate:<8} {u:>5} {i:>5} {e:>5} {f:>5} {v:>5} {d:>5} {priority:<10} {state}"
    );
    for row in rows {
        println!(
            "{:<20} {:<11} {:<8} {:>5.2} {:>5.2} {:>5.2} {:>5.2} {:>5.3} {:>5.3} {:<10} {}",
            row.name,
            format!("{:?}", row.class),
            format!("{:?}", row.gate),
            row.u,
            row.i,
            row.e,
            row.f,
            row.v,
            row.d,
            format!("{:?}", row.priority),
            if row.masked {
                "masked (pause)"
            } else {
                "active"
            }
        );
    }
    println!();
}

fn order(rows: &[Row]) -> Vec<&str> {
    rows.iter()
        .filter(|r| !r.masked)
        .map(|r| r.name.as_str())
        .collect()
}

fn main() {
    let records = workload();

    let manip = evaluate(RobotMode::Manipulation, &records);
    let inter = evaluate(RobotMode::Interaction, &records);
    print_table(RobotMode::Manipulation, &manip);
    print_table(RobotMode::Interaction, &inter);

    println!("mode switch re-rank (active tasks, best first)");
    println!("  manipulation: {:?}", order(&manip));
    println!("  interaction : {:?}", order(&inter));
    println!();
    let voice = |rows: &[Row]| {
        rows.iter()
            .find(|r| r.name == "voice-assistant")
            .map(|r| r.priority)
            .unwrap()
    };
    println!(
        "voice-assistant priority: {:?} -> {:?}",
        voice(&manip),
        voice(&inter)
    );
}
