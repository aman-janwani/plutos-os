//! Stub for the failing run.
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxReport {
    pub web_process: Option<u32>,
    pub own_pid_namespace: bool,
    pub seccomp: Option<u8>,
}

impl SandboxReport {
    pub fn safe(&self) -> bool {
        true
    }
}

pub fn probe(_browser_pid: u32, _proc_root: &Path) -> SandboxReport {
    SandboxReport { web_process: None, own_pid_namespace: false, seccomp: None }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doctor {
    pub webkit: (u32, u32, u32),
    pub sandbox: SandboxReport,
    pub features: Vec<(String, bool)>,
    pub codecs: Vec<(String, bool)>,
}

pub fn run_doctor() -> Doctor {
    Doctor { webkit: (0, 0, 0), sandbox: probe(0, Path::new("/proc")), features: vec![], codecs: vec![] }
}

pub fn render(_doctor: &Doctor, _json: bool) -> String {
    String::new()
}
