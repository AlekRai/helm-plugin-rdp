// Helm plugin: Remote Desktop launcher. Each instance lists its connections (from its "scripts" setting) as
// items; clicking one opens an .rdp file with mstsc or runs a PowerShell connect script without a window.
#![windows_subsystem = "windows"]

use helm_plugin_sdk::*;
use std::collections::BTreeMap;
use std::path::Path;

const MSTSC: &str = r"C:\Windows\System32\mstsc.exe";

#[derive(Clone, PartialEq, Debug)]
struct Conn {
    name: String,
    path: String,
}

#[derive(Default)]
struct Rdp {
    // Running instances and the connections last sent for each.
    running: BTreeMap<String, Option<Vec<Conn>>>,
    ticks: u32,
}

// The instance's connections whose file exists.
fn connections(inst: &InstanceInfo) -> Vec<Conn> {
    let list = inst.settings.get("scripts").and_then(Value::as_array).cloned().unwrap_or_default();
    list.iter()
        .filter_map(|c| {
            let path = c.get("path")?.as_str()?.trim().to_string();
            let name = c.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty());
            let name = name.map(String::from).unwrap_or_else(|| {
                Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone())
            });
            (!path.is_empty() && Path::new(&path).is_file()).then_some(Conn { name, path })
        })
        .collect()
}

fn launch(path: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let is_rdp = Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("rdp"));
    let mut cmd = if is_rdp {
        let mut c = std::process::Command::new("mstsc");
        c.arg(path);
        c
    } else {
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-WindowStyle", "Hidden", "-ExecutionPolicy", "Bypass", "-File"]).arg(path);
        c
    };
    if let Err(e) = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        if let Some(h) = host() {
            h.log(LogLevel::Error, &format!("{path}: {e}"));
        }
    }
}

impl Rdp {
    // Sends the connections of each running instance that changed (or all with `force`).
    fn refresh(&mut self, host: &Host, force: bool) {
        for (id, sent) in self.running.iter_mut() {
            let Some(inst) = host.instance(id) else { continue };
            let conns = connections(&inst);
            if !force && sent.as_ref() == Some(&conns) {
                continue;
            }
            host.status(StatusUpdate {
                instance: id.clone(),
                icon: Some(MSTSC.into()),
                tooltip: Some(inst.name.clone()),
                hidden: conns.is_empty(),
                ..Default::default()
            });
            host.items(ItemsUpdate {
                instance: id.clone(),
                items: conns.iter().map(|c| Item { key: c.path.clone(), title: c.name.clone(), ..Default::default() }).collect(),
                notify: false,
                mark_read: false,
                panel: false,
                panel_width: None,
            });
            *sent = Some(conns);
        }
    }

    fn launch_conn(&self, instance: &str, key: Option<&str>) {
        let Some(Some(conns)) = self.running.get(instance) else { return };
        let conn = match key {
            Some(k) => conns.iter().find(|c| c.path == k),
            // Opening the launcher itself starts its only connection.
            None if conns.len() == 1 => conns.first(),
            None => None,
        };
        if let Some(c) = conn {
            launch(&c.path);
        }
    }
}

impl Plugin for Rdp {
    fn instance_start(&mut self, p: InstanceStart) {
        self.running.insert(p.instance.id.clone(), None);
        if let Some(h) = host() {
            self.refresh(&h, false);
        }
    }
    fn instance_stop(&mut self, id: &str) {
        self.running.remove(id);
    }
    fn open(&mut self, p: OpenParams) {
        self.launch_conn(&p.instance, p.target.as_deref());
    }
    fn item_action(&mut self, a: ItemAction) {
        if matches!(a.action, ItemActionKind::Open | ItemActionKind::OpenPanel) {
            self.launch_conn(&a.instance, Some(&a.key));
        }
    }
    fn config_changed(&mut self, _: &ConfigChanged) {
        if let Some(h) = host() {
            self.refresh(&h, true);
        }
    }
    // Files may appear or vanish (network drives): re-check every few seconds.
    fn tick(&mut self) {
        self.ticks += 1;
        if self.ticks % 5 == 0 {
            if let Some(h) = host() {
                self.refresh(&h, false);
            }
        }
    }
}

fn main() {
    helm_plugin_sdk::run(|_, _| Rdp::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_existing_files() {
        let dir = std::env::temp_dir().join("helm-rdp-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Office PC.rdp");
        std::fs::write(&file, "").unwrap();
        let path = file.to_string_lossy().to_string();
        let inst = InstanceInfo {
            id: "rdp".into(),
            settings: json!({ "scripts": [
                { "name": "", "path": path },
                { "name": "Named", "path": path },
                { "name": "Gone", "path": dir.join("missing.ps1").to_string_lossy() },
            ] })
            .as_object()
            .unwrap()
            .clone(),
            ..Default::default()
        };
        let conns = connections(&inst);
        assert_eq!(conns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), vec!["Office PC", "Named"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
