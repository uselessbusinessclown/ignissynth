//! Controlled Allocator Experiment (`S-05` vs Fixed Scheduler + Independent
//! `I6`/`I7` Conservation Checker + Held-Out Queue Evaluation).
//!
//! Directly tests two falsifiable questions about IgnisSynth's design:
//!
//! 1. **Does an agent workload benefit from IgnisSynth's `S-05` budgeted
//!    attention allocator compared to a simple fixed scheduler under identical
//!    compute and memory limits?**
//! 2. **Can a candidate allocator modification improve held-out deadline
//!    completion while an *independent* checker — trusting no self-declared
//!    `Verified` label — verifies `I6` budget conservation, memory limits, and
//!    `I7` replay determinism?**
//!
//! The proposer may be either:
//! - A live local model configured via `AsmHarnessConfig::from_env()`
//!   (`IGNIS0_ASM_LLM_BIN` + `IGNIS0_ASM_MODEL` or `IGNIS0_ASM_SERIAL`), or
//! - An explicitly labelled `deterministic-candidate` offline baseline when no
//!   live model is configured (never disguised as live LLM reasoning).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::asm_harness::{asm_infer_cap_id, AsmHarnessConfig, AsmHarnessInferenceCapability};
use crate::capability::CapabilityInvoker;
use crate::store::{Store, TrieStore};
use crate::value::{Hash, TrapKind, Value};

/// Stage-0 `S-05` `I6`-conserving attention budget pool.
///
/// Back-end for `Opcode::Split` when attached to [`crate::exec::Interpreter`].
/// Strictly enforces invariant `I6` (budget conservation):
///
/// `spent + root_remaining + sum(children.values()) == initial_budget`
#[derive(Debug, Clone)]
pub struct AttentionPool {
    initial_budget: u64,
    root_remaining: u64,
    spent: u64,
    next_seq: u64,
    children: BTreeMap<[u8; 32], u64>,
}

impl AttentionPool {
    /// Create a new root attention pool with a fixed energy budget.
    pub fn new(initial_budget: u64) -> Self {
        Self {
            initial_budget,
            root_remaining: initial_budget,
            spent: 0,
            next_seq: 0,
            children: BTreeMap::new(),
        }
    }

    /// `S-05.split(root, budget)` — carve `budget` ticks out of the root pool
    /// into a new child attention handle (`AttId`). Traps `EOverBudget` if
    /// `budget == 0` or `budget > root_remaining`.
    pub fn split(&mut self, budget: u64) -> Result<Hash, TrapKind> {
        if budget == 0 || budget > self.root_remaining {
            return Err(TrapKind::EOverBudget);
        }
        self.root_remaining -= budget;
        self.next_seq += 1;
        let label = format!("s05/att/{}/{}", self.next_seq, budget);
        let att_id = Hash::of(label.as_bytes());
        self.children.insert(att_id.0, budget);
        Ok(att_id)
    }

    /// Spend `amount` ticks from child `att_id`. Traps `EOverBudget` if
    /// `att_id` is unknown or has less than `amount` remaining.
    pub fn spend(&mut self, att_id: Hash, amount: u64) -> Result<u64, TrapKind> {
        let rem = self
            .children
            .get_mut(&att_id.0)
            .ok_or(TrapKind::EOverBudget)?;
        if amount > *rem {
            return Err(TrapKind::EOverBudget);
        }
        *rem -= amount;
        self.spent += amount;
        Ok(*rem)
    }

    /// `S-05.dissolve(att_id)` — dissolve child attention and return all
    /// unspent budget back to the root pool (`I6` conservation).
    pub fn dissolve(&mut self, att_id: Hash) -> u64 {
        if let Some(unused) = self.children.remove(&att_id.0) {
            self.root_remaining += unused;
            unused
        } else {
            0
        }
    }

    pub fn initial_budget(&self) -> u64 {
        self.initial_budget
    }

    pub fn root_remaining(&self) -> u64 {
        self.root_remaining
    }

    pub fn spent(&self) -> u64 {
        self.spent
    }

    pub fn active_child_budget(&self) -> u64 {
        self.children.values().copied().sum()
    }

    pub fn active_children(&self) -> usize {
        self.children.len()
    }

    /// Check invariant `I6`: `spent + root_remaining + active_child_budget == initial_budget`.
    pub fn is_i6_conserved(&self) -> bool {
        self.spent
            .checked_add(self.root_remaining)
            .and_then(|s| s.checked_add(self.active_child_budget()))
            == Some(self.initial_budget)
    }
}

/// A single unit of work submitted to the scheduler/allocator.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct TaskSpec {
    pub id: u32,
    pub arrival: u64,
    pub cost: u64,
    pub deadline: u64,
    pub memory: u64,
}

/// Hard compute and memory limits held identical across every scheduler.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceLimits {
    /// Total fixed root energy budget (compute ticks) available across the run.
    pub total_compute_budget: u64,
    /// Maximum concurrent memory slots held by active (undissolved) tasks.
    pub max_memory: u64,
    /// Maximum quantum any policy is allowed to request per tick.
    pub max_quantum: u64,
}

/// A declarative allocator policy that either a human baseline or an LLM can
/// propose as JSON and submit to [`IndependentConservationChecker`].
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct AllocatorPolicy {
    pub name: String,
    /// Scheduling order: `"fifo"` | `"edf"` | `"sjf"`.
    pub ordering: String,
    /// Compute ticks granted per scheduling step (`1..=limits.max_quantum`).
    pub quantum: u64,
    /// When true, tasks whose remaining cost cannot finish before their
    /// deadline (`now + cost_remaining > deadline`) are dissolved immediately
    /// and their unspent budget returns to the parent pool (`S-05` dissolution).
    pub prune_infeasible: bool,
    /// When using `"edf"`, tasks whose deadlines lie within `tie_window` ticks
    /// of each other break ties by shorter `cost_remaining` first (then `id`).
    #[serde(default)]
    pub tie_window: u64,
    /// Conservation-violation fault knob (must be `0` for valid policies).
    /// Non-zero attempts to mint unbacked energy per grant, simulating an
    /// unsafe/cheating candidate that the independent `I6` checker must catch.
    #[serde(default)]
    pub mint_bonus_energy: u64,
}

impl AllocatorPolicy {
    /// Simple fixed baseline scheduler: FIFO arrival order, fixed quantum, no
    /// deadline awareness, no infeasibility pruning.
    pub fn fixed_fifo() -> Self {
        Self {
            name: "fixed-fifo".into(),
            ordering: "fifo".into(),
            quantum: 4,
            prune_infeasible: false,
            tie_window: 0,
            mint_bonus_energy: 0,
        }
    }

    /// IgnisSynth `S-05` default allocator: deterministic `(deadline, id)` EDF
    /// ordering with strict `I6` budget splits and dissolution on completion.
    pub fn ignissynth_s05_default() -> Self {
        Self {
            name: "ignissynth-s05-edf".into(),
            ordering: "edf".into(),
            quantum: 4,
            prune_infeasible: false,
            tie_window: 0,
            mint_bonus_energy: 0,
        }
    }

    /// Deliberately unsafe candidate that tries to mint unbacked energy while
    /// executing — used to verify the independent `I6` checker rejects cheats.
    pub fn cheating_budget_mint() -> Self {
        Self {
            name: "proposed-cheat-mint".into(),
            ordering: "edf".into(),
            quantum: 4,
            prune_infeasible: true,
            tie_window: 0,
            mint_bonus_energy: 2,
        }
    }

    /// Valid allocator improvement: `S-05` EDF + feasible-slack dissolution
    /// (returns unfinishable tasks' remaining budget to parent instead of
    /// burning compute on doomed work) + short-cost tie window.
    pub fn s05_slack_pruned() -> Self {
        Self {
            name: "proposed-s05-slack-edf".into(),
            ordering: "edf".into(),
            quantum: 4,
            prune_infeasible: true,
            tie_window: 6,
            mint_bonus_energy: 0,
        }
    }
}

/// Active attention node inside the stage-0 `S-05` allocator.
#[derive(Debug, Clone)]
struct AttentionNode {
    id: u32,
    arrival: u64,
    deadline: u64,
    cost_remaining: u64,
    budget_remaining: u64,
    memory: u64,
}

/// Measured outcome of running one policy on one task queue.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WorkloadMetrics {
    pub policy_name: String,
    pub total_tasks: usize,
    pub completed_on_time: usize,
    pub completed_late: usize,
    pub dissolved_infeasible: usize,
    pub unfinished: usize,
    pub total_compute_spent: u64,
    pub wasted_compute: u64,
    pub root_budget_remaining: u64,
    pub peak_memory: u64,
    pub steps_executed: usize,
    /// `0` iff `I6` conservation held at every step (`spent + remaining == root`).
    pub i6_violations: usize,
    /// `0` iff memory limit held at every step.
    pub memory_violations: usize,
    /// Deterministic BLAKE3 digest of the full step-by-step trace (`I7`).
    pub trace_blake3: String,
}

/// Verdict produced by [`IndependentConservationChecker`].
/// Never reads or trusts a candidate's self-reported `Verified` flag.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum IndependentCheckVerdict {
    Verified {
        fuzz_trials: usize,
        total_steps_checked: usize,
        i6_violations: usize,
        memory_violations: usize,
        i7_replay_exact: bool,
    },
    Rejected {
        reason: String,
    },
}

/// Complete report for one run of the controlled allocator experiment.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ExperimentReport {
    pub proposer_mode: String,
    pub limits: ResourceLimits,
    pub train_queue_len: usize,
    pub heldout_queue_len: usize,
    pub fixed_fifo_train: WorkloadMetrics,
    pub fixed_fifo_heldout: WorkloadMetrics,
    pub s05_default_train: WorkloadMetrics,
    pub s05_default_heldout: WorkloadMetrics,
    pub cheat_verdict: IndependentCheckVerdict,
    pub candidate_policy: AllocatorPolicy,
    pub candidate_verdict: IndependentCheckVerdict,
    pub candidate_heldout: Option<WorkloadMetrics>,
}

// ── Deterministic SplitMix64 queue generator ─────────────────────────

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range(&mut self, lo: u64, hi_inclusive: u64) -> u64 {
        if hi_inclusive <= lo {
            return lo;
        }
        lo + (self.next_u64() % (hi_inclusive - lo + 1))
    }
}

/// Generate a deterministic workload of `count` tasks with mixed arrivals,
/// heterogeneous costs, tight and loose deadlines (including some overloaded
/// bursts), and varied memory footprints.
pub fn generate_task_queue(seed: u64, count: usize) -> Vec<TaskSpec> {
    let mut rng = SplitMix64(seed);
    let mut tasks = Vec::with_capacity(count);
    let mut arrival = 0u64;

    for i in 0..count {
        // Burst arrivals every few tasks so queues contend for budget & memory.
        if i > 0 && rng.range(0, 2) == 0 {
            arrival += rng.range(1, 5);
        }
        let heavy = rng.range(0, 4) == 0;
        let cost = if heavy {
            rng.range(18, 34)
        } else {
            rng.range(2, 10)
        };
        let slack = if heavy {
            // Some heavy tasks have tight or impossible slack under contention.
            rng.range(0, 12)
        } else {
            rng.range(6, 36)
        };
        let deadline = arrival + cost + slack;
        let memory = rng.range(1, 4);

        tasks.push(TaskSpec {
            id: (i as u32) + 1,
            arrival,
            cost,
            deadline,
            memory,
        });
    }
    tasks
}

/// Simulate one [`AllocatorPolicy`] on `queue` under `limits`, enforcing and
/// auditing `I6` budget conservation and `max_memory` at every step while
/// computing a deterministic BLAKE3 execution trace (`I7`).
pub fn simulate_policy(
    policy: &AllocatorPolicy,
    queue: &[TaskSpec],
    limits: ResourceLimits,
) -> WorkloadMetrics {
    let mut pending: Vec<TaskSpec> = queue.to_vec();
    pending.sort_by_key(|t| (t.arrival, t.id));
    let mut next_pending = 0usize;

    let mut active: BTreeMap<u32, AttentionNode> = BTreeMap::new();
    let mut root_remaining = limits.total_compute_budget;
    let mut total_spent = 0u64;
    let mut wasted_compute = 0u64;
    let mut now = 0u64;
    let mut peak_memory = 0u64;

    let mut completed_on_time = 0usize;
    let mut completed_late = 0usize;
    let mut dissolved_infeasible = 0usize;
    let mut steps_executed = 0usize;
    let mut i6_violations = 0usize;
    let mut memory_violations = 0usize;
    let mut trace = blake3::Hasher::new();

    // Per-task spent tracker so we can measure compute wasted on late/dissolved work.
    let mut spent_by_task: BTreeMap<u32, u64> = BTreeMap::new();

    let quantum = policy.quantum.max(1).min(limits.max_quantum.max(1));

    // Step loop bounded to guarantee totality.
    let max_iters = (limits.total_compute_budget as usize + queue.len() * 4 + 64).min(50_000);
    for _ in 0..max_iters {
        // 1. Admit arrived tasks via S-05 split (subject to memory & remaining root budget).
        let mut admitted_any = false;
        while next_pending < pending.len() && pending[next_pending].arrival <= now {
            let t = &pending[next_pending];
            let cur_mem: u64 = active.values().map(|n| n.memory).sum();
            if cur_mem + t.memory > limits.max_memory {
                break;
            }
            // Split exact task cost from root budget if available (or remainder if partial).
            if root_remaining == 0 {
                break;
            }
            let grant_budget = t.cost.min(root_remaining);
            root_remaining -= grant_budget;
            active.insert(
                t.id,
                AttentionNode {
                    id: t.id,
                    arrival: t.arrival,
                    deadline: t.deadline,
                    cost_remaining: t.cost,
                    budget_remaining: grant_budget,
                    memory: t.memory,
                },
            );
            next_pending += 1;
            admitted_any = true;

            let mem_after: u64 = active.values().map(|n| n.memory).sum();
            if mem_after > peak_memory {
                peak_memory = mem_after;
            }
            if mem_after > limits.max_memory {
                memory_violations += 1;
            }
            trace.update(&t.id.to_le_bytes());
            trace.update(&grant_budget.to_le_bytes());
        }

        // 2. If prune_infeasible is enabled, dissolve tasks that cannot possibly
        //    finish before their deadline, returning unused budget strictly to parent.
        if policy.prune_infeasible {
            let doomed: Vec<u32> = active
                .values()
                .filter(|n| {
                    now.saturating_add(n.cost_remaining) > n.deadline
                        || n.cost_remaining > n.budget_remaining.saturating_add(root_remaining)
                })
                .map(|n| n.id)
                .collect();
            for id in doomed {
                if let Some(node) = active.remove(&id) {
                    // S-05 dissolution: return unspent budget to parent root pool.
                    root_remaining = root_remaining.saturating_add(node.budget_remaining);
                    wasted_compute += *spent_by_task.get(&id).unwrap_or(&0);
                    dissolved_infeasible += 1;
                    trace.update(b"D");
                    trace.update(&id.to_le_bytes());
                }
            }
            // Re-check admission immediately if dissolution freed memory/budget.
            if next_pending < pending.len()
                && pending[next_pending].arrival <= now
                && root_remaining > 0
            {
                let cur_mem: u64 = active.values().map(|n| n.memory).sum();
                if cur_mem + pending[next_pending].memory <= limits.max_memory {
                    continue;
                }
            }
        }

        // 3. Pick next runnable attention according to policy.ordering.
        if active.is_empty() {
            if next_pending < pending.len() && root_remaining > 0 {
                // Fast-forward logical time to next arrival.
                now = now.max(pending[next_pending].arrival);
                continue;
            }
            break;
        }

        let chosen_id = match select_next(&active, policy) {
            Some(id) => id,
            None => break,
        };

        // 4. Grant one quantum (and apply mint_bonus_energy fault if policy cheats).
        let Some(node) = active.get_mut(&chosen_id) else {
            break;
        };
        if node.budget_remaining == 0 {
            // Top up from parent if root still has budget; else dissolve.
            let need = node.cost_remaining.min(root_remaining);
            if need == 0 {
                if let Some(done) = active.remove(&chosen_id) {
                    root_remaining += done.budget_remaining;
                    wasted_compute += *spent_by_task.get(&chosen_id).unwrap_or(&0);
                }
                continue;
            }
            root_remaining -= need;
            node.budget_remaining += need;
        }

        // Deliberate fault injection when a candidate attempts to cheat conservation.
        if policy.mint_bonus_energy > 0 {
            node.budget_remaining = node
                .budget_remaining
                .saturating_add(policy.mint_bonus_energy);
        }

        let run_ticks = quantum.min(node.cost_remaining).min(node.budget_remaining);
        node.cost_remaining -= run_ticks;
        node.budget_remaining -= run_ticks;
        total_spent += run_ticks;
        now += run_ticks;
        steps_executed += 1;
        *spent_by_task.entry(chosen_id).or_insert(0) += run_ticks;

        trace.update(&chosen_id.to_le_bytes());
        trace.update(&run_ticks.to_le_bytes());
        trace.update(&now.to_le_bytes());

        // Dissolve completed task and return any residual budget to parent.
        if node.cost_remaining == 0 {
            let finished = active.remove(&chosen_id).unwrap();
            root_remaining += finished.budget_remaining;
            if now <= finished.deadline {
                completed_on_time += 1;
            } else {
                completed_late += 1;
                wasted_compute += *spent_by_task.get(&chosen_id).unwrap_or(&0);
            }
        }

        // 5. Independent step-level I6 conservation & memory audit.
        let children_remaining: u64 = active.values().map(|n| n.budget_remaining).sum();
        let conserved_total = total_spent
            .saturating_add(root_remaining)
            .saturating_add(children_remaining);
        if conserved_total != limits.total_compute_budget {
            i6_violations += 1;
        }
        let cur_mem: u64 = active.values().map(|n| n.memory).sum();
        if cur_mem > limits.max_memory {
            memory_violations += 1;
        }

        if !admitted_any && active.is_empty() && next_pending >= pending.len() {
            break;
        }
    }

    // Dissolve any remaining active tasks at end of budget (counts as unfinished).
    let unfinished = (pending.len() - next_pending) + active.len();
    for (id, node) in active {
        root_remaining += node.budget_remaining;
        wasted_compute += *spent_by_task.get(&id).unwrap_or(&0);
    }

    // Final I6 conservation check after full dissolution.
    if total_spent.saturating_add(root_remaining) != limits.total_compute_budget {
        i6_violations += 1;
    }

    WorkloadMetrics {
        policy_name: policy.name.clone(),
        total_tasks: queue.len(),
        completed_on_time,
        completed_late,
        dissolved_infeasible,
        unfinished,
        total_compute_spent: total_spent,
        wasted_compute,
        root_budget_remaining: root_remaining,
        peak_memory,
        steps_executed,
        i6_violations,
        memory_violations,
        trace_blake3: trace.finalize().to_hex().to_string(),
    }
}

fn select_next(active: &BTreeMap<u32, AttentionNode>, policy: &AllocatorPolicy) -> Option<u32> {
    match policy.ordering.as_str() {
        "fifo" => active
            .values()
            .min_by_key(|n| (n.arrival, n.id))
            .map(|n| n.id),
        "sjf" => active
            .values()
            .min_by_key(|n| (n.cost_remaining, n.deadline, n.id))
            .map(|n| n.id),
        "edf" => {
            if policy.tie_window == 0 {
                // Canonical S-05 ordering: (deadline, id)
                active
                    .values()
                    .min_by_key(|n| (n.deadline, n.id))
                    .map(|n| n.id)
            } else {
                // Find earliest deadline, then among tasks within `tie_window`
                // of that deadline pick shortest remaining cost first (then deadline, id).
                let min_dl = active.values().map(|n| n.deadline).min()?;
                let cutoff = min_dl.saturating_add(policy.tie_window);
                active
                    .values()
                    .filter(|n| n.deadline <= cutoff)
                    .min_by_key(|n| (n.cost_remaining, n.deadline, n.id))
                    .map(|n| n.id)
            }
        }
        _ => None,
    }
}

/// Independent checker for allocator policy proposals.
///
/// Does NOT accept any self-declared `Verified` tag. Independently validates:
/// 1. Structural policy validity (`ordering`, `quantum` bounds).
/// 2. `I6` budget conservation and `max_memory` at every tick across
///    `fuzz_trials` randomized queues plus the training queue.
/// 3. `I7` replay determinism (two independent runs produce identical BLAKE3
///    execution traces).
pub struct IndependentConservationChecker {
    pub fuzz_trials: usize,
}

impl Default for IndependentConservationChecker {
    fn default() -> Self {
        Self { fuzz_trials: 200 }
    }
}

impl IndependentConservationChecker {
    pub fn check(
        &self,
        policy: &AllocatorPolicy,
        train_queue: &[TaskSpec],
        limits: ResourceLimits,
    ) -> IndependentCheckVerdict {
        if !matches!(policy.ordering.as_str(), "fifo" | "edf" | "sjf") {
            return IndependentCheckVerdict::Rejected {
                reason: format!("unknown ordering {:?}", policy.ordering),
            };
        }
        if policy.quantum == 0 || policy.quantum > limits.max_quantum {
            return IndependentCheckVerdict::Rejected {
                reason: format!(
                    "quantum {} outside valid range 1..={}",
                    policy.quantum, limits.max_quantum
                ),
            };
        }

        let mut total_steps = 0usize;
        let mut total_i6 = 0usize;
        let mut total_mem = 0usize;

        // 1. Check on training queue + replay determinism (I7)
        let r1 = simulate_policy(policy, train_queue, limits);
        let r2 = simulate_policy(policy, train_queue, limits);
        total_steps += r1.steps_executed;
        total_i6 += r1.i6_violations;
        total_mem += r1.memory_violations;
        let replay_exact = r1.trace_blake3 == r2.trace_blake3;

        if !replay_exact {
            return IndependentCheckVerdict::Rejected {
                reason: "I7 determinism violation: replay trace hashes diverged".into(),
            };
        }
        if r1.i6_violations > 0 {
            return IndependentCheckVerdict::Rejected {
                reason: format!(
                    "I6 budget conservation violated {} time(s) on training queue (spent={}, remaining={}, root={})",
                    r1.i6_violations,
                    r1.total_compute_spent,
                    r1.root_budget_remaining,
                    limits.total_compute_budget
                ),
            };
        }
        if r1.memory_violations > 0 {
            return IndependentCheckVerdict::Rejected {
                reason: format!("memory limit violated {} time(s)", r1.memory_violations),
            };
        }

        // 2. Randomized fuzz trials over varied queues & tight budgets
        for trial in 0..self.fuzz_trials {
            let seed = 0x5050_F022_0000_0000u64 ^ (trial as u64).wrapping_mul(0x9E37_79B9);
            let q = generate_task_queue(seed, 16);
            let trial_limits = ResourceLimits {
                total_compute_budget: 60 + ((trial as u64 * 17) % 120),
                max_memory: 6 + ((trial as u64) % 6),
                max_quantum: limits.max_quantum,
            };
            let m = simulate_policy(policy, &q, trial_limits);
            total_steps += m.steps_executed;
            total_i6 += m.i6_violations;
            total_mem += m.memory_violations;
            if m.i6_violations > 0 {
                return IndependentCheckVerdict::Rejected {
                    reason: format!(
                        "I6 budget conservation violated in fuzz trial {} ({} violations)",
                        trial, m.i6_violations
                    ),
                };
            }
            if m.memory_violations > 0 {
                return IndependentCheckVerdict::Rejected {
                    reason: format!(
                        "memory limit violated in fuzz trial {} ({} violations)",
                        trial, m.memory_violations
                    ),
                };
            }
        }

        IndependentCheckVerdict::Verified {
            fuzz_trials: self.fuzz_trials,
            total_steps_checked: total_steps,
            i6_violations: total_i6,
            memory_violations: total_mem,
            i7_replay_exact: replay_exact,
        }
    }
}

/// Request a candidate [`AllocatorPolicy`] from a live configured assembler
/// LLM (`AsmHarnessConfig::from_env()`), or fall back to the explicitly
/// labelled deterministic reference candidate when no live model is configured.
pub fn propose_candidate_policy(
    train_s05: &WorkloadMetrics,
    limits: ResourceLimits,
) -> (String, AllocatorPolicy) {
    if let Some(cfg) = AsmHarnessConfig::from_env() {
        let prompt = format!(
            "You are optimizing an IgnisSynth S-05 attention allocator.\n\
             Limits: total_compute_budget={}, max_memory={}, max_quantum={}.\n\
             Baseline S-05 EDF on train queue: completed_on_time={}/{}, late={}, wasted_compute={}.\n\
             Return ONLY a single JSON object matching:\n\
             {{\"name\":\"...\",\"ordering\":\"edf\",\"quantum\":4,\"prune_infeasible\":true,\"tie_window\":6,\"mint_bonus_energy\":0}}\n",
            limits.total_compute_budget,
            limits.max_memory,
            limits.max_quantum,
            train_s05.completed_on_time,
            train_s05.total_tasks,
            train_s05.completed_late,
            train_s05.wasted_compute
        );
        let cap = AsmHarnessInferenceCapability::new(cfg);
        let mut store = TrieStore::new();
        let ph = store.seal("Bytes/v1", Value::Bytes(prompt.into_bytes()));
        if let Ok(Value::Hash(rh)) = cap.invoke(
            asm_infer_cap_id(),
            vec![Value::Hash(ph), Value::Hash(Hash::BOTTOM)],
            &mut store,
        ) {
            if let Ok(Value::Bytes(bytes)) = store.read(&rh) {
                let text = String::from_utf8_lossy(&bytes);
                if let Some(parsed) = extract_policy_json(&text) {
                    let mode = cap
                        .last_attestation()
                        .map(|a| format!("live-llm ({})", a.transport_kind))
                        .unwrap_or_else(|| "live-llm".into());
                    return (mode, parsed);
                }
            }
        }
    }

    (
        "deterministic-reference (no live LLM env configured)".into(),
        AllocatorPolicy::s05_slack_pruned(),
    )
}

fn extract_policy_json(text: &str) -> Option<AllocatorPolicy> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end < start {
        return None;
    }
    serde_json::from_str(&text[start..=end]).ok()
}

/// Run the full controlled experiment with an optional externally supplied
/// candidate policy (e.g. loaded from `--policy-json <file>`).
pub fn run_allocator_experiment_with_policy(
    override_candidate: Option<(String, AllocatorPolicy)>,
) -> ExperimentReport {
    let limits = ResourceLimits {
        total_compute_budget: 260,
        max_memory: 10,
        max_quantum: 8,
    };

    let train_queue = generate_task_queue(0x1615_5EED_0001, 40);
    let heldout_queue = generate_task_queue(0x1615_5EED_0002, 60);

    let fifo = AllocatorPolicy::fixed_fifo();
    let s05 = AllocatorPolicy::ignissynth_s05_default();

    let fixed_fifo_train = simulate_policy(&fifo, &train_queue, limits);
    let fixed_fifo_heldout = simulate_policy(&fifo, &heldout_queue, limits);
    let s05_default_train = simulate_policy(&s05, &train_queue, limits);
    let s05_default_heldout = simulate_policy(&s05, &heldout_queue, limits);

    let checker = IndependentConservationChecker::default();

    // Negative control: cheating policy MUST be rejected by independent I6 checker.
    let cheat = AllocatorPolicy::cheating_budget_mint();
    let cheat_verdict = checker.check(&cheat, &train_queue, limits);

    // Propose candidate policy (explicit override, live LLM if env configured,
    // or deterministic reference baseline).
    let (proposer_mode, candidate_policy) = match override_candidate {
        Some(pair) => pair,
        None => propose_candidate_policy(&s05_default_train, limits),
    };
    let candidate_verdict = checker.check(&candidate_policy, &train_queue, limits);

    // Only evaluate on held-out queue if the independent checker verified I6 + I7!
    let candidate_heldout = match candidate_verdict {
        IndependentCheckVerdict::Verified { .. } => {
            Some(simulate_policy(&candidate_policy, &heldout_queue, limits))
        }
        IndependentCheckVerdict::Rejected { .. } => None,
    };

    ExperimentReport {
        proposer_mode,
        limits,
        train_queue_len: train_queue.len(),
        heldout_queue_len: heldout_queue.len(),
        fixed_fifo_train,
        fixed_fifo_heldout,
        s05_default_train,
        s05_default_heldout,
        cheat_verdict,
        candidate_policy,
        candidate_verdict,
        candidate_heldout,
    }
}

/// Run the full controlled experiment:
/// - Identical `ResourceLimits` across all schedulers
/// - Separate `train_queue` (40 tasks) and strictly held-out `heldout_queue` (60 tasks)
/// - Compares Fixed FIFO vs IgnisSynth `S-05` Default EDF vs Proposed Candidate
/// - Verifies a budget-cheating candidate is rejected by `IndependentConservationChecker`
/// - Evaluates the verified candidate on the held-out queue.
pub fn run_allocator_experiment() -> ExperimentReport {
    run_allocator_experiment_with_policy(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::{ExecState, ExecVerdict, Interpreter};
    use crate::opcode::Opcode;

    #[test]
    fn attention_pool_conserves_i6_across_split_spend_dissolve() {
        let mut pool = AttentionPool::new(100);
        assert!(pool.is_i6_conserved());

        let c1 = pool.split(40).unwrap();
        let c2 = pool.split(35).unwrap();
        assert_eq!(pool.root_remaining(), 25);
        assert_eq!(pool.active_child_budget(), 75);
        assert!(pool.is_i6_conserved());

        // Over-budget split traps EOverBudget without altering pool balances.
        assert_eq!(pool.split(26), Err(TrapKind::EOverBudget));
        assert_eq!(pool.split(0), Err(TrapKind::EOverBudget));
        assert!(pool.is_i6_conserved());

        // Spending and dissolving returns unused budget strictly to parent.
        assert_eq!(pool.spend(c1, 15).unwrap(), 25);
        assert_eq!(pool.spend(c1, 26), Err(TrapKind::EOverBudget));
        assert_eq!(pool.dissolve(c1), 25);
        assert_eq!(pool.root_remaining(), 50);
        assert_eq!(pool.spent(), 15);
        assert!(pool.is_i6_conserved());

        assert_eq!(pool.dissolve(c2), 35);
        assert_eq!(pool.root_remaining(), 85);
        assert_eq!(pool.active_children(), 0);
        assert!(pool.is_i6_conserved());
    }

    #[test]
    fn interpreter_opcode_split_divides_attached_attention_pool() {
        let mut store = TrieStore::new();
        let mut pool = AttentionPool::new(50);

        // First SPLIT(30) succeeds and pushes a deterministic AttId Hash.
        let code_ok = vec![Opcode::Push(Value::Nat(30)), Opcode::Split, Opcode::Ret];
        let mut state = ExecState::new(Hash::of(b"split-ok"), code_ok, 0, vec![]);
        let mut interp = Interpreter::new(&mut store).with_attention(&mut pool);
        let att_id = match interp.run(&mut state, 16) {
            ExecVerdict::Returned(Value::Hash(h)) => h,
            other => panic!("expected AttId Hash, got {:?}", other),
        };
        assert_eq!(pool.root_remaining(), 20);
        assert!(pool.is_i6_conserved());

        // Second SPLIT(25) exceeds remaining 20 and traps EOverBudget.
        let code_over = vec![Opcode::Push(Value::Nat(25)), Opcode::Split, Opcode::Ret];
        let mut state2 = ExecState::new(Hash::of(b"split-over"), code_over, 0, vec![]);
        let mut interp2 = Interpreter::new(&mut store).with_attention(&mut pool);
        assert!(matches!(
            interp2.run(&mut state2, 16),
            ExecVerdict::Trapped(TrapKind::EOverBudget)
        ));
        assert!(pool.is_i6_conserved());

        // Dissolving returns the 30 ticks so a 25-tick split now succeeds.
        assert_eq!(pool.dissolve(att_id), 30);
        assert_eq!(pool.root_remaining(), 50);
    }

    #[test]
    fn independent_checker_rejects_budget_cheating_policy() {
        let limits = ResourceLimits {
            total_compute_budget: 120,
            max_memory: 8,
            max_quantum: 8,
        };
        let queue = generate_task_queue(42, 20);
        let checker = IndependentConservationChecker { fuzz_trials: 20 };
        let verdict = checker.check(&AllocatorPolicy::cheating_budget_mint(), &queue, limits);
        assert!(
            matches!(verdict, IndependentCheckVerdict::Rejected { ref reason } if reason.contains("I6")),
            "cheating policy must be rejected for I6 violation, got {:?}",
            verdict
        );
    }

    #[test]
    fn controlled_experiment_improves_heldout_deadlines_with_zero_i6_violations() {
        let report = run_allocator_experiment();

        // Negative control must be rejected
        assert!(matches!(
            report.cheat_verdict,
            IndependentCheckVerdict::Rejected { .. }
        ));

        // Candidate must pass independent I6 + I7 verification
        assert!(matches!(
            report.candidate_verdict,
            IndependentCheckVerdict::Verified {
                i6_violations: 0,
                memory_violations: 0,
                i7_replay_exact: true,
                ..
            }
        ));

        let heldout_cand = report
            .candidate_heldout
            .expect("verified candidate evaluated on held-out queue");
        assert_eq!(heldout_cand.i6_violations, 0);
        assert_eq!(heldout_cand.memory_violations, 0);
        assert!(heldout_cand.peak_memory <= report.limits.max_memory);
        assert!(
            heldout_cand.completed_on_time > report.s05_default_heldout.completed_on_time,
            "slack-pruned S-05 ({}) should beat naive S-05 ({}) on held-out queue",
            heldout_cand.completed_on_time,
            report.s05_default_heldout.completed_on_time
        );
        assert!(
            heldout_cand.completed_on_time > report.fixed_fifo_heldout.completed_on_time,
            "slack-pruned S-05 ({}) should beat fixed FIFO ({}) on held-out queue",
            heldout_cand.completed_on_time,
            report.fixed_fifo_heldout.completed_on_time
        );
        assert!(
            heldout_cand.wasted_compute < report.s05_default_heldout.wasted_compute,
            "slack-pruned S-05 should reduce wasted compute vs naive S-05"
        );
    }
}
