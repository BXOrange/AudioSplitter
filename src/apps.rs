//! Laufende Anwendungen: welche Ton ausgeben und welche Prozesse zu ihnen gehören.

use std::collections::{BTreeSet, HashMap};

use anyhow::Result;

pub use crate::platform::{display_name, normalize, processes, with_audio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// Programmname in der Form von [`normalize`].
    pub name: String,
}

pub fn normalize_all<'a>(names: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
    let names = names.into_iter().map(|name| normalize(name));
    names.filter(|name| !name.is_empty()).collect()
}

/// Prozesse, deren Stream zusammen mit ihren Kindprozessen alle gewählten
/// Anwendungen genau einmal abdeckt.
pub fn roots<'a>(processes: &'a [Process], selected: &BTreeSet<String>) -> Vec<&'a Process> {
    let by_pid: HashMap<u32, &Process> = processes.iter().map(|p| (p.pid, p)).collect();
    let covered_by_ancestor = |process: &Process| {
        let mut seen = BTreeSet::from([process.pid]);
        let mut current = process.parent;
        // Wiederverwendete Prozessnummern können Kreise bilden.
        while seen.insert(current) {
            match by_pid.get(&current) {
                Some(parent) if selected.contains(&parent.name) => return true,
                Some(parent) => current = parent.parent,
                None => return false,
            }
        }
        false
    };
    processes
        .iter()
        .filter(|p| selected.contains(&p.name) && !covered_by_ancestor(p))
        .collect()
}

/// Stand für das Auswahlmenü.
#[derive(Debug, Default)]
pub struct Overview {
    pub with_audio: BTreeSet<String>,
    pub running: BTreeSet<String>,
}

pub fn overview() -> Result<Overview> {
    Ok(Overview {
        with_audio: with_audio()?,
        running: processes()?.into_iter().map(|p| p.name).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, name: &str) -> Process {
        Process {
            pid,
            parent,
            name: name.into(),
        }
    }

    fn root_pids(processes: &[Process], selected: &[&str]) -> Vec<u32> {
        let selected: BTreeSet<String> = selected.iter().map(|s| s.to_string()).collect();
        roots(processes, &selected).iter().map(|p| p.pid).collect()
    }

    #[test]
    fn each_sound_is_captured_only_once() {
        let running = [
            process(1, 0, "explorer.exe"),
            process(10, 1, "browser.exe"),
            process(11, 10, "browser.exe"),
            process(12, 11, "helfer.exe"),
            process(13, 12, "player.exe"),
            process(20, 1, "player.exe"),
            process(30, 99, "browser.exe"),
        ];
        assert_eq!(root_pids(&running, &["browser.exe"]), [10, 30]);
        // Der Player unter dem Browser steckt schon in dessen Stream.
        assert_eq!(
            root_pids(&running, &["browser.exe", "player.exe"]),
            [10, 20, 30]
        );
        assert_eq!(root_pids(&running, &["player.exe"]), [13, 20]);
        assert!(root_pids(&running, &["fehlt.exe"]).is_empty());
    }

    #[test]
    fn circular_parents_do_not_hang() {
        let running = [process(1, 2, "a.exe"), process(2, 1, "b.exe")];
        assert_eq!(root_pids(&running, &["a.exe"]), [1]);
    }
}
