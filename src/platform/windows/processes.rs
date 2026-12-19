//! Laufende Prozesse und ihre Audiositzungen.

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

use crate::{apps::Process, tr};

/// Einheitliche Schreibweise: `Spotify` und `spotify.EXE` werden `spotify.exe`.
pub fn normalize(name: &str) -> String {
    let name = name.trim().to_lowercase();
    if name.is_empty() || name.ends_with(".exe") {
        name
    } else {
        name + ".exe"
    }
}

/// Name für die Anzeige, ohne `.exe`.
pub fn display_name(name: &str) -> &str {
    name.strip_suffix(".exe").unwrap_or(name)
}

/// Alle laufenden Prozesse.
pub fn processes() -> Result<Vec<Process>> {
    let mut found = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).context(tr!(
            "Cannot list the running applications",
            "Laufende Anwendungen können nicht ermittelt werden"
        ))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_normalized() {
        assert_eq!(normalize(" Spotify "), "spotify.exe");
        assert_eq!(normalize("VLC.EXE"), "vlc.exe");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn own_process_is_listed() {
        let pid = std::process::id();
        assert!(processes().unwrap().iter().any(|p| p.pid == pid));
    }
}
