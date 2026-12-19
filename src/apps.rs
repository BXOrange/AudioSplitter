//! Laufende Anwendungen: welche Ton ausgeben und welche Prozesse zu ihnen gehören.

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result};
use wasapi::{DeviceEnumerator, Direction};
use windows::Win32::{
    Foundation::CloseHandle,
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    /// Programmname in der Form von [`normalize`].
    pub name: String,
}

/// Einheitliche Schreibweise: `Spotify` und `spotify.EXE` werden `spotify.exe`.
pub fn normalize(name: &str) -> String {
    let name = name.trim().to_lowercase();
    if name.is_empty() || name.ends_with(".exe") {
        name
    } else {
        name + ".exe"
    }
}

pub fn normalize_all<'a>(names: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
    let names = names.into_iter().map(|name| normalize(name));
    names.filter(|name| !name.is_empty()).collect()
}

/// Alle laufenden Prozesse.
pub fn processes() -> Result<Vec<Process>> {
    let mut found = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
            .context("Laufende Anwendungen können nicht ermittelt werden")?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0);
            let name = &entry.szExeFile[..len.unwrap_or(entry.szExeFile.len())];
            found.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(name).to_lowercase(),
            });
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    Ok(found)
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

/// Name für die Anzeige, ohne `.exe`.
pub fn display_name(name: &str) -> &str {
    name.strip_suffix(".exe").unwrap_or(name)
}

/// Programme, die Ton ausgeben oder seit ihrem Start ausgegeben haben, auf
/// allen Ausgabegeräten. Der aufrufende Thread muss COM initialisiert haben.
pub fn with_audio() -> Result<BTreeSet<String>> {
    let names: HashMap<u32, String> = processes()?.into_iter().map(|p| (p.pid, p.name)).collect();
    let mut found = BTreeSet::new();
    let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
    for device in &devices {
        // Ein einzelnes nicht lesbares Gerät soll die Liste nicht verhindern.
        let Ok(sessions) =
            device.and_then(|d| d.get_iaudiosessionmanager()?.get_audiosessionenumerator())
        else {
            continue;
        };
        for i in 0..sessions.get_count().unwrap_or(0) {
            // Nummer 0 steht für die Systemklänge.
            let pid = sessions.get_session(i).and_then(|s| s.get_process_id());
            if let Some(name) = pid
                .ok()
                .filter(|&pid| pid != 0)
                .and_then(|pid| names.get(&pid))
            {
                found.insert(name.clone());
            }
        }
    }
    // Das eigene Mithören zählt auch als Audiositzung.
    if let Some(own) = names.get(&std::process::id()) {
        found.remove(own);
    }
    Ok(found)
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
    fn names_are_normalized() {
        assert_eq!(normalize(" Spotify "), "spotify.exe");
        assert_eq!(normalize("VLC.EXE"), "vlc.exe");
        assert_eq!(normalize(""), "");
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

    #[test]
    fn own_process_is_listed() {
        let pid = std::process::id();
        assert!(processes().unwrap().iter().any(|p| p.pid == pid));
    }
}
