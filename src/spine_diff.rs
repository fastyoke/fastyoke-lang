// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: Apache-2.0

//! Which live jobs a new guarantee leaves off the spine.
//!
//! [`spine_diff`] reads the old board, the new board, and the states those
//! jobs are in. It names each job that is off the new spine, and the aside
//! edges on the new board that walk back to that spine. It does not change
//! a job's state, and it does not read a database. Schema versioning is
//! unsigned, so install does not call this function.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::compiled::Board;

/// A job and the state it is in. The id is copied into the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveState<'a> {
    /// Caller-chosen job id.
    pub id: &'a str,
    /// The job's current state.
    pub state: &'a str,
}

/// One aside edge on the way back to the new guarantee.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsideStep {
    /// The event that fires the edge.
    pub event: String,
    /// The state the edge leaves.
    pub from: String,
    /// The state the edge enters.
    pub to: String,
}

/// A live job whose state is not on the new guarantee.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OffSpine {
    /// The job id from [`LiveState`].
    pub id: String,
    /// The state the job is in.
    pub state: String,
    /// The new board does not declare this state.
    pub removed: bool,
    /// Aside edges on the new board from this state to a guarantee state,
    /// shortest path, declaration order. Empty when the state was removed
    /// or no aside path reaches the spine.
    pub aside: Vec<AsideStep>,
}

/// The guarantee's membership change, and the live jobs it leaves off the spine.
///
/// There is no field that assigns a job a new state. A job in a removed
/// state stays where it is; the caller decides what to do with the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpineDiff {
    /// States on the old guarantee and absent from the new one, in the old order.
    pub lost: Vec<String>,
    /// States on the new guarantee and absent from the old one, in the new order.
    pub inserted: Vec<String>,
    /// Live jobs whose state is not on the new guarantee, in the order given.
    pub off_spine: Vec<OffSpine>,
}

/// Compare two boards against the states live jobs are in.
///
/// A board pair that names no guarantee reports nobody: there is no spine
/// to leave. When the old board names one and the new board does not, every
/// live job is off the spine and no aside path is offered, because the new
/// board has nowhere to return to.
#[must_use]
pub fn spine_diff(old: &Board, new: &Board, live: &[LiveState<'_>]) -> SpineDiff {
    let new_spine = spine_of(new);
    let old_spine = spine_of(old);
    let lost = old
        .guarantee
        .iter()
        .filter(|state| !new_spine.contains(state.as_str()))
        .cloned()
        .collect();
    let inserted = new
        .guarantee
        .iter()
        .filter(|state| !old_spine.contains(state.as_str()))
        .cloned()
        .collect();
    let mut off_spine = Vec::new();
    if new.guarantee.is_empty() && old.guarantee.is_empty() {
        return SpineDiff {
            lost,
            inserted,
            off_spine,
        };
    }
    let declared = declared_states(new);
    for job in live {
        if new_spine.contains(job.state) {
            continue;
        }
        let removed = !declared.contains(job.state);
        let aside = if removed || new.guarantee.is_empty() {
            Vec::new()
        } else {
            aside_return(new, job.state, &new_spine)
        };
        off_spine.push(OffSpine {
            id: job.id.to_owned(),
            state: job.state.to_owned(),
            removed,
            aside,
        });
    }
    SpineDiff {
        lost,
        inserted,
        off_spine,
    }
}

/// The board's guarantee (its spine) as a set of state names.
fn spine_of(board: &Board) -> HashSet<&str> {
    board.guarantee.iter().map(String::as_str).collect()
}

/// The names of every state the board declares.
fn declared_states(board: &Board) -> HashSet<&str> {
    board
        .states
        .iter()
        .map(|state| state.name.as_str())
        .collect()
}

/// Shortest aside path from `start` to any state in `spine`.
/// Edges are taken in declaration order, so two paths of equal length
/// resolve to the one the board writes first.
fn aside_return(board: &Board, start: &str, spine: &HashSet<&str>) -> Vec<AsideStep> {
    let mut queue = VecDeque::new();
    let mut seen = HashSet::new();
    let mut parent: HashMap<String, AsideStep> = HashMap::new();
    seen.insert(start.to_owned());
    queue.push_back(start.to_owned());
    let mut landed = None;
    while let Some(state) = queue.pop_front() {
        for transition in &board.transitions {
            if !transition.aside || transition.from != state || transition.from == transition.to {
                continue;
            }
            if !seen.insert(transition.to.clone()) {
                continue;
            }
            parent.insert(
                transition.to.clone(),
                AsideStep {
                    event: transition.event.clone(),
                    from: transition.from.clone(),
                    to: transition.to.clone(),
                },
            );
            if spine.contains(transition.to.as_str()) {
                landed = Some(transition.to.clone());
                break;
            }
            queue.push_back(transition.to.clone());
        }
        if landed.is_some() {
            break;
        }
    }
    let Some(mut cursor) = landed else {
        return Vec::new();
    };
    let mut steps = Vec::new();
    while cursor != start {
        let Some(step) = parent.remove(&cursor) else {
            break;
        };
        cursor.clone_from(&step.from);
        steps.push(step);
    }
    steps.reverse();
    steps
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use crate::compiled::{Idempotency, State, Transition, UiAliases};
    use std::collections::BTreeMap;

    fn board(guarantee: &[&str], states: &[&str], edges: &[(&str, &str, &str, bool)]) -> Board {
        Board {
            entity_name: "Job".to_owned(),
            ui_aliases: UiAliases {
                singular: "Job".to_owned(),
                plural: "Jobs".to_owned(),
            },
            states: states
                .iter()
                .enumerate()
                .map(|(index, name)| State {
                    name: (*name).to_owned(),
                    is_initial: index == 0,
                    color: None,
                    sla: None,
                })
                .collect(),
            transitions: edges
                .iter()
                .map(|(event, from, to, aside)| Transition {
                    event: (*event).to_owned(),
                    from: (*from).to_owned(),
                    to: (*to).to_owned(),
                    guard: None,
                    actions: Vec::new(),
                    requires_signature: false,
                    aside: *aside,
                    idempotency: None,
                    fail_state: None,
                    actors: Vec::new(),
                })
                .collect(),
            terminal_states: Vec::new(),
            state_labels: BTreeMap::new(),
            guarantee: guarantee.iter().map(|state| (*state).to_owned()).collect(),
            idempotency: Idempotency::default(),
            invariants: Vec::new(),
            enforce_actors: false,
        }
    }

    fn step(event: &str, from: &str, to: &str) -> AsideStep {
        AsideStep {
            event: event.to_owned(),
            from: from.to_owned(),
            to: to.to_owned(),
        }
    }

    #[test]
    fn a_job_in_a_removed_state_is_named_and_not_repointed() {
        let old = board(
            &["Dispatched", "EnRoute", "OnSite", "Closed"],
            &["Dispatched", "EnRoute", "OnSite", "Closed", "PartsHold"],
            &[
                ("dispatch", "Dispatched", "EnRoute", false),
                ("arrive", "EnRoute", "OnSite", false),
                ("hold", "OnSite", "PartsHold", true),
                ("release", "PartsHold", "OnSite", true),
                ("close", "OnSite", "Closed", false),
            ],
        );
        let new = board(
            &["Dispatched", "OnSite", "Closed"],
            &["Dispatched", "OnSite", "Closed", "PartsHold"],
            &[
                ("dispatch", "Dispatched", "OnSite", false),
                ("hold", "OnSite", "PartsHold", true),
                ("release", "PartsHold", "OnSite", true),
                ("close", "OnSite", "Closed", false),
            ],
        );
        let report = spine_diff(
            &old,
            &new,
            &[
                LiveState {
                    id: "crew-1",
                    state: "EnRoute",
                },
                LiveState {
                    id: "crew-2",
                    state: "OnSite",
                },
                LiveState {
                    id: "crew-3",
                    state: "PartsHold",
                },
            ],
        );
        assert_eq!(report.lost, vec!["EnRoute".to_owned()]);
        assert!(report.inserted.is_empty());
        assert_eq!(
            report.off_spine,
            vec![
                OffSpine {
                    id: "crew-1".to_owned(),
                    state: "EnRoute".to_owned(),
                    removed: true,
                    aside: Vec::new(),
                },
                OffSpine {
                    id: "crew-3".to_owned(),
                    state: "PartsHold".to_owned(),
                    removed: false,
                    aside: vec![step("release", "PartsHold", "OnSite")],
                },
            ]
        );
    }

    #[test]
    fn an_aside_names_the_way_back_when_the_state_stays() {
        let old = board(
            &["Dispatched", "EnRoute", "OnSite"],
            &["Dispatched", "EnRoute", "OnSite"],
            &[
                ("dispatch", "Dispatched", "EnRoute", false),
                ("arrive", "EnRoute", "OnSite", false),
            ],
        );
        let new = board(
            &["Dispatched", "OnSite"],
            &["Dispatched", "EnRoute", "OnSite"],
            &[
                ("dispatch", "Dispatched", "OnSite", false),
                ("arrive", "EnRoute", "OnSite", false),
                ("return", "EnRoute", "OnSite", true),
            ],
        );
        let report = spine_diff(
            &old,
            &new,
            &[LiveState {
                id: "crew-1",
                state: "EnRoute",
            }],
        );
        assert_eq!(
            report.off_spine,
            vec![OffSpine {
                id: "crew-1".to_owned(),
                state: "EnRoute".to_owned(),
                removed: false,
                aside: vec![step("return", "EnRoute", "OnSite")],
            }]
        );
    }

    #[test]
    fn a_plain_edge_back_is_not_the_aside() {
        let old = board(
            &["Dispatched", "EnRoute", "OnSite"],
            &["Dispatched", "EnRoute", "OnSite"],
            &[("arrive", "EnRoute", "OnSite", false)],
        );
        let new = board(
            &["Dispatched", "OnSite"],
            &["Dispatched", "EnRoute", "OnSite"],
            &[("arrive", "EnRoute", "OnSite", false)],
        );
        let report = spine_diff(
            &old,
            &new,
            &[LiveState {
                id: "crew-1",
                state: "EnRoute",
            }],
        );
        assert!(report.off_spine[0].aside.is_empty());
        assert!(!report.off_spine[0].removed);
    }

    #[test]
    fn an_inserted_state_leaves_jobs_on_the_spine() {
        let old = board(
            &["Dispatched", "OnSite"],
            &["Dispatched", "OnSite"],
            &[("arrive", "Dispatched", "OnSite", false)],
        );
        let new = board(
            &["Dispatched", "EnRoute", "OnSite"],
            &["Dispatched", "EnRoute", "OnSite"],
            &[
                ("dispatch", "Dispatched", "EnRoute", false),
                ("arrive", "EnRoute", "OnSite", false),
            ],
        );
        let report = spine_diff(
            &old,
            &new,
            &[
                LiveState {
                    id: "crew-1",
                    state: "Dispatched",
                },
                LiveState {
                    id: "crew-2",
                    state: "OnSite",
                },
            ],
        );
        assert_eq!(report.inserted, vec!["EnRoute".to_owned()]);
        assert!(report.lost.is_empty());
        assert!(report.off_spine.is_empty());
    }

    #[test]
    fn the_short_aside_wins_and_a_cycle_does_not_loop() {
        let old = board(
            &["OnSite"],
            &["OnSite", "EnRoute", "Hold"],
            &[("arrive", "EnRoute", "OnSite", false)],
        );
        let new = board(
            &["OnSite"],
            &["OnSite", "EnRoute", "Hold", "Loop"],
            &[
                ("wander", "EnRoute", "Hold", true),
                ("release", "Hold", "OnSite", true),
                ("return", "EnRoute", "OnSite", true),
                ("spin", "Loop", "Loop", true),
                ("again", "Loop", "Hold", true),
            ],
        );
        let report = spine_diff(
            &old,
            &new,
            &[
                LiveState {
                    id: "crew-1",
                    state: "EnRoute",
                },
                LiveState {
                    id: "crew-2",
                    state: "Loop",
                },
            ],
        );
        assert_eq!(
            report.off_spine,
            vec![
                OffSpine {
                    id: "crew-1".to_owned(),
                    state: "EnRoute".to_owned(),
                    removed: false,
                    aside: vec![step("return", "EnRoute", "OnSite")],
                },
                OffSpine {
                    id: "crew-2".to_owned(),
                    state: "Loop".to_owned(),
                    removed: false,
                    aside: vec![
                        step("again", "Loop", "Hold"),
                        step("release", "Hold", "OnSite"),
                    ],
                },
            ]
        );
    }

    #[test]
    fn boards_with_no_guarantee_name_nobody() {
        let bare = board(
            &[],
            &["Open", "Closed"],
            &[("close", "Open", "Closed", false)],
        );
        let report = spine_diff(
            &bare,
            &bare,
            &[LiveState {
                id: "job-1",
                state: "Open",
            }],
        );
        assert!(report.lost.is_empty());
        assert!(report.inserted.is_empty());
        assert!(report.off_spine.is_empty());
    }

    #[test]
    fn dropping_the_guarantee_names_every_live_job() {
        let old = board(
            &["Open", "Closed"],
            &["Open", "Closed"],
            &[("close", "Open", "Closed", false)],
        );
        let new = board(
            &[],
            &["Open", "Closed"],
            &[("close", "Open", "Closed", false)],
        );
        let report = spine_diff(
            &old,
            &new,
            &[
                LiveState {
                    id: "job-1",
                    state: "Open",
                },
                LiveState {
                    id: "job-2",
                    state: "Closed",
                },
            ],
        );
        assert_eq!(report.lost, vec!["Open".to_owned(), "Closed".to_owned()]);
        assert_eq!(report.off_spine.len(), 2);
        assert!(report.off_spine.iter().all(|job| job.aside.is_empty()));
        assert!(report.off_spine.iter().all(|job| !job.removed));
    }
}
