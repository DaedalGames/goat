//! Which of the processes that carry a launch's marker a sweep ends (#8154).
//!
//! The marker is an environment entry, so everything a tool command starts inherits it, a database server or a desktop
//! app included. It says where a process came from, not whom it belongs to. That is read from its live ancestors.

use super::scan::Info;
use std::collections::{HashMap, HashSet};

/// Processes by pid and kernel identity ([super::scan::identity]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tree(HashSet<(i32, u64)>);

/// What a sweep ends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The launch is over: a stop, the CLI's own exit, a dead host. Everything that carries its marker goes, detached
    /// jobs included (#5694), except what launchd started: `open` hands an app the caller's environment, and that app
    /// was never a process of the launch.
    #[default]
    Launch,
    /// A planned reclaim of an idle engine: nobody stopped anything, and an engine with background work of its own is
    /// not reclaimed. Only the engine goes: the CLI and what descends from it, in whatever group or session. A
    /// process that had left that tree (`nohup`, a daemon and the helpers it restarts) stays.
    Reclaim(Tree),
}

impl Tree {
    pub(crate) fn insert(&mut self, pid: i32, identity: u64) {
        self.0.insert((pid, identity));
    }

    /// One `<pid> <identity>` line per process.
    pub(crate) fn to_text(&self) -> String {
        self.0
            .iter()
            .map(|(pid, identity)| format!("{pid} {identity}\n"))
            .collect()
    }

    /// [Self::to_text] read back; a line that is not one is left out, so a damaged file spares more, never less.
    pub(crate) fn from_text(text: &str) -> Self {
        let line = |line: &str| {
            let (pid, identity) = line.split_once(' ')?;
            Some((pid.parse().ok()?, identity.parse().ok()?))
        };
        Self(text.lines().filter_map(line).collect())
    }
}

impl Scope {
    /// Whether a sweep of this scope ends the marked process `pid` of the process table `procs` (which leaves out this
    /// process and launchd). A process of a reclaimed tree is remembered: it stays one when its parent ends first.
    pub(super) fn ends(&mut self, pid: i32, procs: &HashMap<i32, Info>) -> bool {
        let mut line = std::iter::successors(procs.get_key_value(&pid), |(_, info)| {
            procs.get_key_value(&info.ppid)
        })
        // A table read while processes come and go could hold a loop.
        .take(procs.len());
        match self {
            Self::Launch => !line.last().is_some_and(|(_, top)| top.by_launchd),
            Self::Reclaim(tree) => {
                let ends = line.any(|(pid, info)| tree.0.contains(&(*pid, info.id)));
                if ends && let Some(info) = procs.get(&pid) {
                    tree.insert(pid, info.id);
                }
                ends
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (pid, parent, started by launchd); a process's identity is its pid plus 1000.
    fn table(rows: &[(i32, i32, bool)]) -> HashMap<i32, Info> {
        let info = |ppid, id, by_launchd| Info {
            uid: 0,
            ppid,
            pgid: 0,
            id,
            by_launchd,
            zombie: false,
        };
        (rows.iter())
            .map(|(pid, ppid, launchd)| (*pid, info(*ppid, *pid as u64 + 1000, *launchd)))
            .collect()
    }

    #[test]
    fn a_launch_ends_everything_marked_but_what_launchd_started() {
        let procs = table(&[
            (10, 1, false), // a daemon that detached itself
            (11, 10, false),
            (20, 1, true), // an app a command opened, and its helper
            (21, 20, false),
            (30, 31, false), // a loop
            (31, 30, false),
        ]);
        let ended: Vec<i32> = [10, 11, 20, 21, 30]
            .into_iter()
            .filter(|pid| Scope::Launch.ends(*pid, &procs))
            .collect();
        assert_eq!(ended, [10, 11, 30]);
    }

    #[test]
    fn a_reclaim_ends_the_tree_it_was_given_and_remembers_its_members() {
        let mut tree = Tree::default();
        tree.insert(10, 1010);
        let mut scope = Scope::Reclaim(Tree::from_text(&format!("{}junk\n7", tree.to_text())));
        let procs = table(&[
            (10, 1, false),
            (11, 10, false),
            (12, 11, false),
            (40, 1, false), // detached from the tree
            (41, 40, false),
            (30, 31, false),
            (31, 30, false),
        ]);
        assert!(scope.ends(12, &procs));
        assert!([40, 41, 30].iter().all(|pid| !scope.ends(*pid, &procs)));
        // Its parents ended; a new process that got the CLI's pid is not the CLI.
        let mut procs = table(&[
            (12, 1, false),
            (13, 12, false),
            (10, 1, false),
            (14, 10, false),
        ]);
        procs.get_mut(&10).unwrap().id = 9;
        assert!(scope.ends(12, &procs) && scope.ends(13, &procs));
        assert!(!scope.ends(10, &procs) && !scope.ends(14, &procs));
    }
}
