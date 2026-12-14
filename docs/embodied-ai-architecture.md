# 具身智能操作系统架构草案：OpenHarmony × ValueOS

> **状态：草案（draft），未立项。** 目标是回答「开源鸿蒙 + ValueOS 能否支撑具身智能操作系统」，
> 并把任务模型与价值维度设计细化到可评估的程度。落地路径与风险一并列出，供决策取舍。
> 竞品对照（RoboOH 开源鸿蒙具身智能的调度实现）见 [robooh-competitive-analysis.md](robooh-competitive-analysis.md)。

---

## 1. 定位与分层

具身智能（机器人/具身智能体）的操作系统核心问题是**混合关键性任务仲裁**：
运动控制环路、感知、规划、人机交互、后台任务共享异构算力（MCU + CPU + NPU），
安全关键任务不能被低价值任务拖慢，低价值任务又不能饿死。这正是 ValueOS 的适用域。

两者的分工（沿用三库架构边界）：

| 层 | 承担者 | 职责 |
|---|---|---|
| 设备/内核底座 | OpenHarmony | LiteOS-M（关节 MCU）、标准系统（主控/NPU）、分布式软总线（端-边-云） |
| 价值智能层 | ValueOS core | 任务打分、价值密度、优先级决策（公式与模型只在 core） |
| 策略执行层 | Adapter（valueos-ohos） | 采样 Ability/QoS → TaskContext；决策 → QoS/RT/LiteOS-M 优先级 |

现有接入面（`valueos-openharmony/crates/valueos-ohos`）：
`AbilityTaskSource`（Ability/QoS 采样）、`OhosKernelBackend`（内核钩子执行决策）、
`QosLevel` 五级（Critical/High/Medium/Low/Background），以及离线可测的
`MockAbilityManager` / `MockKernelHook`。本草案的改动都落在这层与 core 的维度定义上。

---

## 2. 任务模型（详细）

### 2.1 任务分类（TaskClass）

| 类 | 名称 | 典型任务 | 触发/周期 | Deadline 特征 | 典型执行位置 |
|---|---|---|---|---|---|
| **C0** | 安全监控 | 急停看门狗、力矩/速度限制器、碰撞检测、倾覆保护 | 事件 + 周期 1ms 级 | 硬实时，错过即事故 | 独立核 / 锁步 MCU |
| **C1** | 运动控制 | 关节伺服（1–10 kHz）、力控（1 kHz）、姿态稳定（100 Hz–1 kHz） | 严格周期 | 硬实时，WCET 已知 | MCU（LiteOS-M）/ 主控 RT 线程 |
| **C2** | 感知 | 视觉/激光 SLAM（10–30 Hz）、触觉阵列、听觉前端、场景理解 | 周期 + 流式 | 软实时，结果有保鲜期 | 主控 CPU / NPU |
| **C2** | 规划决策 | 运动规划（10–100 Hz）、抓取规划、任务规划/LLM 决策（低频） | 事件/周期 | 软实时，窗口 10–100ms | 主控 CPU / NPU / 云端 |
| **C3** | 人机交互 | 语音合成、表情驱动、AR 呈现、对话管理 | 事件驱动 | 软实时，体验敏感 | 主控 CPU / NPU |
| **C3** | 系统/后台 | 日志、遥测上传、OTA、模型更新、建图回传、备份 | 尽力而为 | 无 | 任意 |

### 2.2 任务属性（TaskContext 扩展）

核心契约 `valueos_core::types::TaskContext` 不变，具身场景通过 `features` + adapter
侧元数据携带扩展字段；如后续确有通用需求，再提升为一等字段：

| 字段 | 类型 | 说明 |
|---|---|---|
| `task_class` | enum C0..C3 | 上表分类；决定执行门槛（见 §4） |
| `criticality` | S0–S3 | 失效后果分级（S0=人身伤害 … S3=体验劣化），参考 ISO 10218 / IEC 61508 的思路简化 |
| `period_us` / `deadline_us` / `wcet_us` | u64 | 周期、相对截止期、最坏执行时间；C0/C1 必填 |
| `mode_mask` | bitset | 任务在哪些机器人模式下激活（见 2.3） |
| `goal_id` | id | 所属任务目标（抓取/导航/对话），用于重要性归因 |
| `freshness_half_life_ms` | u64 | 结果保鲜半衰期（感知帧 ≈ 33ms，地图 ≈ 5s，日志 ≈ ∞） |
| `placement` | MCU/CPU/NPU/Remote | 期望/实际执行位置，参与放置与迁移决策 |

### 2.3 机器人模式（Mode）与任务集掩码

价值权重与任务集都是**模式相关**的。模式由任务规划器/安全监控切换：

| 模式 | 激活任务集 | 权重侧重（见 §3.3） |
|---|---|---|
| `emergency`（急停/碰撞/倾覆） | 仅 C0 + 刹车控制 | 紧迫度 0.8 |
| `locomotion`（移动/导航） | C0 + C1 全量 + 定位/避障 + 低频交互 | 紧迫 0.45 / 重要 0.35 |
| `manipulation`（操作/抓取） | C0 + C1 + 手眼感知 + 抓取规划 + 交互 | 重要 0.45 / 紧迫 0.35 |
| `interaction`（对话/待机） | C0 降频 + 交互 + 低速感知 | 体验 0.45 |
| `charging`（充电/维护） | C0 低配 + 后台任务 | 后台放开，交互沉底 |

模式切换是**价值决策的一等事件**：切换瞬间重算权重、按 `mode_mask` 过滤任务集、
对被摘除任务发降级/暂停动作（不杀进程，压到最低执行级）。

### 2.4 任务生命周期与反馈闭环

```
注册（静态任务表 / Ability 创建）
   → 采样（AbilityTaskSource / 内核事件）
   → 评估（价值维度打分，§3）
   → 决策（密度 D → 优先级/截止期预算）
   → 执行（OhosKernelBackend：QoS / RT / LiteOS-M prio）
   → 反馈（实际执行率、deadline miss、超 WCET）
        ├─ deadline miss 率高 → 下个 tick U（紧迫度）自动上浮
        └─ 实际耗时持续超 WCET → R（资源消耗）上调并降低其密度
```

反馈让价值调度**自适应**：扰动（热降频、突发负载）下任务的真实代价被在线修正，
而不是依赖静态表。

---

## 3. 价值维度设计（详细）

### 3.1 维度定义

具身场景把现有 core 三维（value / importance / emotion）扩展为 **4 个加权维度 + 1 个门槛**。
打分全部归一到 [0,1]。

| 维度 | 记号 | 定义 | 打分来源 | 保鲜性 |
|---|---|---|---|---|
| **时效紧迫度** | **U** | 截止期逼近程度。周期任务 `U = clamp(1 − slack/(k·WCET))`（k≈2）；事件任务按队列等待时间指数上升 | 调度器在线计算 | 实时 |
| **目标重要性** | **I** | 对当前 `goal_id` 目标的贡献度。抓取目标下：抓取规划 0.95 > 手眼感知 0.7 > 表情 0.1 | 任务规划器输出 goal attribution，core 查表/模型打分 | 随模式/目标变 |
| **交互体验** | **E** | 用户在环质量贡献：语音响应、避障平滑度、动作自然度 | 交互管理器订阅权重 | 模式相关 |
| **数据新鲜度** | **F** | 结果的时效价值。`F = 2^(−age/half_life)`：感知帧 33ms 半衰期，旧帧价值趋 0 | 采样时间戳在线计算 | 强衰减 |

**安全门槛（非加权维度）**：`criticality ∈ {S0, S1}` 或 `task_class == C0` 的任务
**不进入价值竞争**——它们直接钉在最高执行级（§4）。理由见 §7 风险 1。

### 3.2 聚合公式

```
V(p) = w_u·U + w_i·I + w_e·E + w_f·F        （模式相关权重，Σw = 1）

R(p) = λ_cpu·cpu + λ_mem·mem + λ_io·io + λ_en·energy + λ_th·thermal
       默认 λ = (0.35, 0.15, 0.15, 0.20, 0.15)   ← 较通用版增加能耗/热两项

D(p) = V(p) / (R(p) + ε),  ε = 0.5
```

与现行 core 的关系：`D = V/(R+ε)` 的形式、阈值切档（0.8/0.6/0.4/0.2）、
`ScheduleDecision` 契约全部复用；变化是维度集合（+F、−emotion 改造为 E）、
权重的**模式化**、R 增加能耗/热。实现上是 core 的 `ValueAssessor`/`DensityCalculator`
参数化扩展，不改契约、不破坏既有三库边界。

### 3.3 模式—权重表

| 模式 | w_u（紧迫） | w_i（重要） | w_e（体验） | w_f（新鲜） |
|---|---|---|---|---|
| `emergency` | 0.80 | 0.20 | 0.00 | 0.00 |
| `locomotion` | 0.45 | 0.35 | 0.10 | 0.10 |
| `manipulation` | 0.35 | 0.45 | 0.10 | 0.10 |
| `interaction` | 0.20 | 0.25 | 0.45 | 0.10 |
| `charging` | 0.15 | 0.25 | 0.10 | 0.50 |

### 3.4 打分算例（manipulation 模式，5 任务）

权重取 (0.35, 0.45, 0.10, 0.10)，ε=0.5，R 权重见 3.2。阈值：≥0.8 Critical、
≥0.6 High、≥0.4 Medium、≥0.2 Low、<0.2 Background。
下表由 `cargo run -p valueos-ohos --example embodied_p0` 生成（P0 算例，含元数据取值）：

| 任务 | 类 | U | I | E | F | V | R | D | 优先级 |
|---|---|---|---|---|---|---|---|---|---|
| `joint-servo-r` | C1 | 0.95 | 0.90 | 0.20 | 0.87 | 0.845 | 0.19 | 1.224 | **门槛（RtBudget→SCHED_DEADLINE）** |
| `grasp-planner` | C2 | 0.60 | 0.95 | 0.15 | 0.71 | 0.723 | 0.35 | 0.848 | Critical |
| `slam-frontend` | C2 | 0.50 | 0.70 | 0.10 | 0.81 | 0.581 | 0.41 | 0.642 | High |
| `voice-assistant` | C3 | 0.35 | 0.30 | 0.90 | 0.50 | 0.398 | 0.19 | 0.578 | Medium |
| `telemetry-uploader` | C3 | 0.00 | 0.05 | 0.02 | 0.93 | 0.118 | 0.18 | 0.173 | Background（mode_mask 摘除） |

排序符合直觉：伺服走门槛通道，抓取规划压过 SLAM（目标归因），语音保中档体验，
遥测沉底且被 manipulation 的 mode_mask 摘除。切到 `interaction` 模式后权重复算：
**voice-assistant 升到 Critical（D=0.873）登顶**，slam 保持 Medium（0.443），
grasp/telemetry 被摘除——这就是模式自适应的效果，也是 demo 里最直观的对照点。

### 3.5 在线修正

- 连续 2 个窗口 deadline miss → `U ← min(1, U + 0.2)`（紧迫度上浮，此后每满 2 个连续 miss 窗口再 +0.2）；
- 实测执行时间 > 1.5×WCET → `R ← R × 1.2`（代价上浮，自然降密，封顶 ×2.0）；
- 感知帧超保鲜期 → F→0，任务自然降级或被调度器合并/丢帧；
- 干净窗口（无 miss 且未超 WCET）→ 两项修正按 1/2 衰减回收（草案未定回收速度，
  P0 实现取半衰式，避免一次性扰动永久留痕；`valueos_core::embodied::FeedbackTracker`）。

---

## 4. 执行映射（价值 → 各层调度原语）

| 通道 | Linux（valueos 既有路径） | OHOS 标准系统 | LiteOS-M（MCU） |
|---|---|---|---|
| C0 安全 | SCHED_FIFO 99 / 独立核 | QoS Critical + RT 线程 | 最高抢占优先级 + 看门狗 |
| C1 控制 | SCHED_DEADLINE（runtime/period） | RT 线程 + QoS Critical | 固定高优先级 + 核预留 |
| C2 D≥0.8 | nice −10 / cpu.weight 800 | QoS High（前台 Ability） | 高优先级档 |
| C2/C3 0.4≤D<0.8 | nice 0~+5 / weight 50~100 | QoS Medium/Low | 中优先级档 |
| C3 D<0.2 | nice +10 / weight 10 | QoS Background | 空闲档 |

决策 tick 建议：C0/C1 密集期 5–20ms，待机 100ms。打分推理必须走旁路缓存
（`refresh_scores` 语义：用户态批量打分，内核侧查表），单次打分 < 1ms。

---

## 5. 与 OpenHarmony 的结合点

1. **Ability / QoS**：`AbilityTaskSource` 采样 Ability 生命周期与 QoS 等级，
   `OhosKernelBackend` 把决策写回 QoS 等级/线程优先级（P1 阶段的主要动作）。
2. **分布式软总线**：端-边-云放置与迁移。NPU 饱和时按价值密度决定哪个任务迁移
   （D 高的留本地，D 低且可分割的上云）；多机协同时价值分数是资源协商的共同语。
3. **异构分层**：C0/C1 钉在 LiteOS-M/独立核，C2/C3 在标准系统上竞争——
   跨 OS 的价值决策由 core 统一给出，各 adapter 只做映射（三库铁律不变）。

---

## 6. 分层落地路径（P0–P3，镜像 L1–L4 节奏）

| 阶段 | 内容 | 验收 |
|---|---|---|
| **P0 仿真验证** | valueos-ohos mock 扩展：AbilityRecord 增加 class/period/deadline/goal 字段；实现 §3 打分与模式切换；跑通 2.3 模式切换算例 | 纯用户态、CI 全绿；对照表输出模式切换前后的优先级重排 |
| **P1 用户态 QoS 映射** | 真机（RK3568/RK3588 + OpenHarmony 4.x）上经 Ability/QoS API 应用决策（类比 L2 的 nice/cgroup 旁路） | 混合负载 A/B：关键任务延迟/份额改善数据 |
| **P2 内核执行** | 标准系统内核钩子 + LiteOS-M 优先级直写（`OhosKernelBackend` 去 mock）；C1 走 RT 预算 | deadline miss 率对比；安全门槛通道验证 |
| **P3 分布式价值调度** | 软总线放置/迁移 + 跨设备价值协商 | 双机/端云算力不均场景下的任务迁移 demo |

---

## 7. 风险与开放问题

1. **硬实时与安全认证**：C0/C1 必须脱离价值竞争（门槛通道），否则 IEC 61508 / ISO 13849
   的确定性论证无法成立。价值调度只治理 C2/C3 及 C1 的核间带宽分配。
2. **打分开销**：在线推理延迟必须显著小于控制周期；方案是旁路缓存 + 降频打分
   （感知打分 10Hz 足够），必要时用小模型/查表替代 ONNX。
3. **重要性归因依赖任务图**：I 维度需要任务规划器输出 goal attribution；
   在规划器缺席的早期阶段，退化为静态 class 查表（P0 即如此）。
4. **与 OHOS 自带调度的仲裁边界**：OHOS 有自身 QoS/负载均衡策略。建议定位为
   「ValueOS 提出建议值，OHOS 调度兜底执行」，冲突时以安全门槛 > OHOS 默认 > 价值建议为序。
5. **价值维度的主观性**：E/I 的权重本质上是产品取向，需要在真机调参中固化；
   建议权重作为配置/模型下发，而不是硬编码。

---

## 附：与现状的差距清单

- `valueos-core`：维度从 3 扩到 4（+F，emotion→E）、权重模式化、R 增加能耗/热——
  均为参数化扩展，契约（TaskContext/ScheduleDecision/TaskSource/ScheduleBackend）不变。
- `valueos-ohos`：`AbilityRecord`/`KernelPolicyAction` 增加 task_class、周期属性；
  `QosLevel` 已具备五级映射基础。
- 新增：模式管理器（mode mask + 权重切换）、反馈修正回路、放置/迁移（P3）。
