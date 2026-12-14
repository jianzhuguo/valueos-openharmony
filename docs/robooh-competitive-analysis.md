# RoboOH 调度实现 × ValueOS 架构 竞品对照

> 调研日期：2027-01。对象是 GitCode 上的开源鸿蒙具身智能项目（发行版名 **RoboOH**，
> 组织 [openharmony-robot](https://gitcode.com/openharmony-robot)）。
> 证据以官方 README/文档为主（详见 §5 证据与边界），结论供具身架构草案
> [embodied-ai-architecture.md](embodied-ai-architecture.md) 的定位与 P1–P3 路径参考。

---

## 1. RoboOH 是什么

| 项 | 事实 |
|---|---|
| 定位 | 开源鸿蒙具身智能操作系统项目（OpenHarmony × Embodied AI），愿景「让开源鸿蒙成为具身智能世界的操作系统底座」 |
| 治理 | 开源鸿蒙具身智能 PMC（筹），委员选举已公示；联系 `robot-dev@openharmony.io` |
| 发行版 | **RoboOH 2.0**（2026-11-13 发布）；此前 OpenHarmony EmbodiedAI 1.0.1（2026-05-22） |
| 规模 | 106 仓库、914 star、305 fork、40.6 万下载（调研时点） |
| 许可 | Apache-2.0 为主 |
| 范围 | 五层（本体形态—应用能力—系统服务—工具链—算力与外设）；三类：具身智能底座（基础服务/LeRobot 框架/MuJoCo 工具）、参考平台与标准（开发板/模拟器/接口标准）、行业示范（人形/无人机/工业） |
| 主要组件 | IBMW（中间件）、RoboFrame（AI 执行框架，源自 openEuler Embedded IB-Robot）、smartserve（多模型推理服务）、oh_robot_sim（具身模拟器，NL/遥操作/VLA）、ROS 核心鸿蒙化、开发板适配（香橙派/昇龙） |

SIG 共 18 个（Architecture/Release/ROS Common/Smart Server/Embodied Model/DevBoard/
Simulator/ROS ACC/IDE/Robot Communication and Control Framework/Pytorch/DORA/SLAM/
LeRobot/PERIPHERAL/UAV/micro ROS/teaching）。**其中没有调度或资源管理方向的 SIG**；
「机器人通信与控制框架 SIG」章程覆盖中间件通信控制框架与感知/控制基础服务，未涉及调度策略。

---

## 2. RoboOH 的调度实现（扒到的两层）

### 2.1 IBMW（C++ 中间件）——执行器与线程调度层

- **任务模型**：module（`Setup/Run/Stop` 生命周期）+ 执行器框架（`src/core/engine/`）。
  执行器类型：`thread_pool`（Asio）、`strand`（池内串行）、`parallel`（TBB）、
  `dedicated`（独立线程+队列）、`timer`（时间轮，`dt_us`）。调度 API 是
  `Dispatch()/DispatchAfter()/CreateTimer()` + C++20 协程。
- **实时手段**：执行器 YAML 配置 `thread_sched_policy: "SCHED_FIFO:50"` 与
  `thread_bind_cpu`——即**静态配置的 OS 线程优先级 + 绑核**；有实测脚本覆盖
  SCHED_FIFO/RR + 绑核。
- **看门狗**：`watchdog` 监控队列深度（`queue_threshold`）与线程池超时告警
  （`timeout_alarm_threshold_us`）——**只告警，不强制**。
- **消息 QoS**：DDS 风格（reliability/history/depth），**无优先级/截止期语义**。
- **未见**：SCHED_DEADLINE、WCET/deadline 调度、准入控制、cgroup/nice、
  速率单调、混合关键性概念。

### 2.2 RoboFrame / RT-Infer——推理请求调度层（真正的调度故事）

- **推理服务 Global Scheduler**（`inference_service`，可选 `runtime_scheduler.enable`）：
  session 服务（Open/Dispatch/Close）路由模型请求，**每请求携带
  priority + 绝对 deadline（UTC 毫秒）+ fallback 链**。
- **队列策略**：FIFO（默认）或 **EDF**（按 deadline 排序）；可选**预测准入**
  （基于 `runtime_execution` v2 实测画像）；内存准入（`max_retained_input_bytes`、
  `REQUEST_CAPACITY`）、逐帧准入配额、设备租约/隔离；priority-0 兜底。
- **非抢占**：官方明确「Global 不抢占已开始的执行，EDF 也不保证完成时间」。
- **RT-Infer 3.0**（Ascend 310P1 AI-Core 跨进程调度）：FIFO/NICE/PFP 三种模式、
  客户端优先级 0–7、PFP 作为低优 kernel 的**准入门控**、周期任务准入预算、
  `priorityctl.py` CPU 绑定、96 个共享 stream 槽位；请求优先级透传到 OM 执行。
- **计算放置**：边缘-云分布式执行（Edge pipeline + `cloud_inference.launch.py`），
  功能上是大小脑分离（但文档未用「大小脑」一词）。
- **未见**：RoboFrame 自身无 OS 级线程调度（委托 IBMW）、无 cgroup、
  无 WCET 保证（画像只是实测预测）。

### 2.3 大脑与任务入口（embodied_agent）

认知大脑在 `agent/embodied_agent`：ASR 文本 → `TaskEntryNode` 产出 `TaskCommand`
→ `agent_plan_node`（LLM 规划出 workflow_steps）→ `task_executor_node`；
`action_dispatch` 是「安全小脑」（Action Chunking + 水位线 Hold/Stop 降级），
`robot_config` 是系统总控（launch 编排 + contract_builder）。**任务级 priority 的
源头在这里**：`TaskCommand.priority` 在入口硬编码为常量 1（`task_type` 同时置为
`"unplanned"` 占位），全仓无第二处改写——任务级调度连手填决策都还没有。
`dispatch_binding.task_budget` 带 started_at/deadline，是紧迫度打分的现成输入。

### 2.4 一句话概括

> RoboOH 的调度 = **执行器层的静态线程策略**（IBMW：SCHED_FIFO 固定值/绑核）
> + **推理请求的准入与排队**（RoboFrame：priority 0-7 + deadline + FIFO/EDF + 预测准入）
> + **任务入口的常量 priority**（embodied_agent：`TaskCommand.priority = 1`）。
> 各层之间没有统一的优先级决策——**priority 由调用方自己填甚至写死，
> 系统不做「谁更重要」的判断**。

---

## 3. 对照表：RoboOH vs ValueOS（具身架构草案）

| 维度 | RoboOH（实测见 §2） | ValueOS 架构（草案 §2–§4） | 差距判断 |
|---|---|---|---|
| 任务建模 | module/executor + ROS 节点 + 推理 session | TaskClass C0–C3 + period/deadline/WCET + mode_mask + goal_id | 我们显式建模周期/截止/关键性；它们任务元数据薄 |
| 优先级来源 | 静态 YAML（SCHED_FIFO:50）、调用方手填 0–7、任务入口常量 1 | 价值公式 U/I/E/F 动态计算 + 模式权重 | **核心差异**：它们没有价值层，不判断「谁重要」 |
| Deadline | 推理请求绝对 deadline + EDF 排队（非抢占） | U 紧迫度进价值；C1 走 RT 预算通道；miss 反馈抬 U | 互补：它们的 deadline 机制可作为执行侧原语 |
| 准入控制 | **有**：预测准入、内存准入、帧配额、设备租约 | mode_mask 摘除 + C0/C1 门槛通道（P0 简化版） | **它们领先**；P1+ 应对齐准入语义 |
| 抢占/RT | 线程级 SCHED_FIFO 静态；推理非抢占 | C0 Pinned / C1 RT 预算（规划 SCHED_DEADLINE / LiteOS-M prio） | 互补：我们的 RT 通道设计更系统 |
| 混合关键性 | 无显式概念（0–7 由调用方给） | 显式 C0–C3 + safety 门槛（不进价值竞争） | **核心差异**：我们有，它们无 |
| 自适应/反馈 | 实测画像仅用于准入预测 | FeedbackTracker：miss 抬 U、超 WCET 惩 R、半衰回收 | **核心差异**：闭环修正只有我们有 |
| 执行映射 | SCHED_FIFO/绑核（IBMW）、Ascend stream（RT-Infer） | nice/cgroup（L2）→ SCHED_EXT（L3）→ OHOS QoS（P1） | 互补：目标同构，机制不同层 |
| 分布式放置 | 边缘-云推理 split | 软总线放置/迁移（P3） | 同向，可对接 |
| 看护/告警 | watchdog 队列深度/超时告警（不强制） | 暂无（反馈闭环是决策侧） | 可吸收其告警作为观测输入 |

---

## 4. 定位结论与融入路径

**结论：不竞争，互补。** RoboOH 解决的是「机器人软件怎么搭、推理请求怎么排队」，
缺的恰恰是 ValueOS 的位置——**价值层（谁更重要）**：

1. **priority 的决策来源**：RoboFrame 的 0–7 依赖调用方手填。ValueOS 的 U/I/E/F
   打分可以作为 Global Scheduler 的输入——决策侧替代手填，这是我们最直接的插入点。
2. **混合关键性仲裁**：控制环路/感知/后台目前靠 IBMW 静态 YAML。C0–C3 门槛通道 +
   模式切换正是这块的空白。
3. **反馈闭环**：它们的实测画像只做准入预测；我们的 miss/超 WCET 修正可以同时
   反哺其预测准入（更准的画像 = 更好的准入）。

**融入路径（对 P1–P3 的修订建议）**：

- **P1 扩展双目标**：QoS 映射不止对 OHOS Ability，同时输出 RoboFrame request
  priority（0–7 映射表）与 IBMW executor `thread_sched_policy` 建议值。
- **接口形态**：`ScheduleDecision` → (OHOS QoS, RoboFrame priority, IBMW policy)
  三路映射，adapter 只做映射的铁律不变。
- **社区路径**：按其 PMC/SIG 机制提「价值调度」方向（现有 18 SIG 均不覆盖）；
  先以 RoboFrame Global Scheduler 的 priority 提供者身份切入，比另立调度层阻力小。
- **可吸收项**：其预测准入/设备租约值得在我们 P2 的准入控制里参考；
  watchdog 告警可作为 FeedbackTracker 的观测输入之一。

---

## 5. 证据与边界

- **证据级别**：官方 README、user-guide（IBMW YAML 参考）、`rt_infer_v3.md`、
  `inference_service` README、SIG 章程与 SIG 列表、组织页公告。GitCode 文件树
  为 JS 渲染不可抓取；源文件经 `raw.gitcode.com/<owner>/<repo>/files/master/<path>` 读取。
- **未做**：逐行读 C++/Python 源码；RoboOH 2.0 release notes 正文（公告页 JS 渲染失败）。
- **「未见」的含义**：文档未提及 ≠ 源码确认不存在。对照表中的缺失项应按此理解。
- **"RoboMaestro" 待核**：社区传闻存在与 RoboFrame 并列的独立大脑组件 RoboMaestro，
  但 GitCode 公开仓库/代码/议题搜索均无命中（`openharmony-robot/RoboMaestro` 404）；
  可能属 RoboOH 2.0 公告（页面 JS 渲染未能读取正文）中的未发布组件，拿到出处后复核。
- 取证时间 2027-01；RoboOH 迭代快（2.0 发布于 2026-11），结论需定期复核。
