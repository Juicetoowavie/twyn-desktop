use super::{arg, host};
use crate::{models, store};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Looks,
    Changes,
    Internet,
    Unknown,
    Deletes,
    Password,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Self::Looks => "just looks",
            Self::Changes => "changes things",
            Self::Internet => "uses the internet",
            Self::Unknown => "unknown",
            Self::Deletes => "deletes things",
            Self::Password => "administrator access · system prompt only",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Explained {
    pub summary: String,
    pub risk: Risk,
    pub level: &'static str,
}

pub fn explain(name: &str, args: &Value) -> Explained {
    use Risk::*;
    let path = arg(args, "path");
    let (summary, risk) = match name {
        "run_command" => describe(arg(args, "command")),
        "write_file" if arg(args, "content").is_empty() => (
            format!("Warning: saving blank text to {path} can erase all existing contents."),
            Deletes,
        ),
        "write_file" => (
            format!("Saves the complete text to {path}, replacing any existing contents"),
            Changes,
        ),
        "read_file" if super::private(&super::expand(path)) => {
            (format!("Opens a private file: {path}"), Looks)
        }
        "read_file" => (format!("Reads {path}"), Looks),
        "remember" => ("Saves this to your Me page".into(), Changes),
        "fetch_url" => (
            format!("Sends a request to {}", host(arg(args, "url"))),
            Internet,
        ),
        "web_search" => (
            "Sends your search words to a search service".into(),
            Internet,
        ),
        _ => ("Runs an unfamiliar action".into(), Unknown),
    };
    Explained {
        summary,
        risk,
        level: risk.label(),
    }
}

// Summaries are for display only. Never infer permission from a description.
fn describe(cmd: &str) -> (String, Risk) {
    use Risk::*;
    let mut risk = Looks;
    let mut lines = Vec::new();
    let mut quote = None;
    let parts = cmd.split(|c| {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        }
        quote.is_none() && matches!(c, '|' | '&' | ';' | '\n')
    });
    for part in parts {
        let mut words = part.split_whitespace();
        let Some(first) = words.find(|w| {
            if w.eq_ignore_ascii_case("sudo") {
                risk = Password;
                return false;
            }
            !w.split_once('=').is_some_and(|(key, _)| {
                !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
        }) else {
            continue;
        };
        let program = first.to_ascii_lowercase();
        let args: Vec<_> = words.collect();
        let has = |s: &str| args.iter().any(|a| a.eq_ignore_ascii_case(s));
        let (text, kind) = match program.trim_end_matches(".exe") {
            "df" | "get-psdrive" | "get-volume" => ("Checks how much disk space is free", Looks),
            "du" if risk == Password => (
                "Measures disk usage including protected folders. Folder names and sizes will appear in chat",
                Looks,
            ),
            "du" => ("Checks how much space files use", Looks),
            "journalctl" if has("--disk-usage") => ("Measures system journal storage", Looks),
            "systemctl" if has("--failed") => ("Lists failed system units", Looks),
            "lsblk" => ("Lists storage devices and filesystems", Looks),
            "free" | "vm_stat" => ("Checks memory use", Looks),
            "uptime" => ("Checks how long your computer has been on", Looks),
            "sw_vers" | "uname" | "systeminfo" | "get-computerinfo" | "get-ciminstance" => {
                ("Checks system information", Looks)
            }
            "hostname" if args.is_empty() || has("-I") => {
                ("Checks your computer’s name or address", Looks)
            }
            "ipconfig" if args.is_empty() => ("Checks your network address", Looks),
            "ls" | "dir" | "get-childitem" => ("Lists files and folders", Looks),
            "cat" | "head" | "tail" | "get-content" => ("Reads text", Looks),
            "grep" | "select-string" => ("Looks for matching text", Looks),
            "ps" | "get-process" => ("Lists running programs", Looks),
            "rm" | "del" | "erase" | "rmdir" | "remove-item" | "unlink" => {
                ("Deletes files or folders", Deletes)
            }
            "format" | "format-volume" | "mkfs" | "dd" => ("Can overwrite a drive", Deletes),
            "cp" | "copy" | "copy-item" => ("Copies files and may replace existing ones", Changes),
            "mv" | "move" | "move-item" => ("Moves or renames files", Changes),
            "mkdir" | "md" => ("Creates a folder", Changes),
            "touch" | "set-content" | "out-file" | "tee" => ("Creates or changes files", Changes),
            "chmod" | "chown" => ("Changes who can access files", Changes),
            "shutdown" | "reboot" | "restart-computer" | "stop-computer" => {
                ("Shuts down or restarts your computer", Changes)
            }
            "apt" | "apt-get" | "brew" | "winget" | "dnf" if has("install") => {
                ("Installs software", Changes)
            }
            "curl" | "wget" | "invoke-webrequest" | "invoke-restmethod" => {
                let site = args
                    .iter()
                    .map(|a| a.trim_matches(['\'', '"']))
                    .find(|a| a.starts_with("https://") || a.starts_with("http://"));
                lines.push(site.map_or_else(
                    || "Contacts the internet".into(),
                    |s| format!("Sends a request to {}", host(s)),
                ));
                risk = risk.max(Internet);
                continue;
            }
            _ => {
                lines.push(format!("Runs the program {first}"));
                risk = risk.max(Unknown);
                continue;
            }
        };
        lines.push(text.into());
        risk = risk.max(kind);
    }
    if cmd.contains('>') {
        lines.push("Redirects output and may overwrite a file".into());
        risk = risk.max(Changes);
    }
    if lines.is_empty() || quote.is_some() || cmd.contains(['$', '`', '(', ')']) {
        lines.push("May run other instructions".into());
        risk = risk.max(Unknown);
    }
    if cmd
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|s| matches!(s, "sudo" | "doas" | "runas" | "pkexec" | "su"))
    {
        risk = Password;
    }
    (lines.join(" · "), risk)
}

static AUTO: AtomicU8 = AtomicU8::new(0);
pub fn permission_mode() -> &'static str {
    match AUTO.load(Ordering::Relaxed) {
        1 => "auto",
        2 => "unsafe",
        _ => "safe",
    }
}
pub fn auto() -> bool {
    AUTO.load(Ordering::Relaxed) > 0
}

pub fn load_auto(db: &Connection, model: &str) {
    AUTO.store(
        if !model.is_empty() && store::get(db, "auto_model").as_deref() == Some(model) {
            match store::get(db, "auto_approve").as_deref() {
                Some("1") => 1,
                Some("2") => 2,
                _ => 0,
            }
        } else {
            0
        },
        Ordering::Relaxed,
    );
}

pub fn save_auto(db: &Connection, model: &str, on: bool) -> anyhow::Result<()> {
    save_permission_mode(db, model, if on { "auto" } else { "safe" })
}

pub fn save_permission_mode(db: &Connection, model: &str, mode: &str) -> anyhow::Result<()> {
    let value = match mode {
        "safe" => "0",
        "auto" => "1",
        "unsafe" => "2",
        _ => anyhow::bail!("Unknown permission mode"),
    };
    let tx = db.unchecked_transaction()?;
    store::set(&tx, "auto_model", model)?;
    store::set(&tx, "auto_approve", value)?;
    tx.commit()?;
    load_auto(db, model);
    Ok(())
}

pub fn auto_warning(model: &str) -> &'static str {
    let size = if let Some(m) = models::catalog().iter().find(|m| m.id == model) {
        if m.tool_score.is_some_and(|n| n < 0.75) {
            0.0
        } else {
            m.params
        }
    } else {
        model
            .match_indices(['b', 'B'])
            .filter_map(|(i, _)| {
                let s = &model[..i];
                if model[i + 1..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
                    return None;
                }
                s.rsplit(|c: char| !c.is_ascii_digit() && c != '.')
                    .next()?
                    .parse::<f64>()
                    .ok()
            })
            .next()
            .unwrap_or_default()
    };
    if size < 3.0 {
        "Not recommended for this model. It may pick the wrong command or overwrite files without asking. Keep backups. Switch Auto mode off in Settings at any time."
    } else if size <= 14.0 {
        "This model can run simple commands and overwrite files without asking. Mistakes can cause data loss. Keep backups and turn Auto mode off in Settings when finished."
    } else {
        "Even capable models make mistakes. Twyn can run simple commands and overwrite files without asking. Keep backups and turn Auto mode off in Settings when finished."
    }
}

// Restrict automatic shell use to simple commands, fixed probes and a narrow
// grammar for combining read-only diagnostics.
pub(crate) fn automatic(name: &str, args: &Value) -> bool {
    match name {
        "write_file" => !arg(args, "content").is_empty() && ordinary_path(arg(args, "path")),
        "run_command" => {
            let cmd = arg(args, "command");
            simple_command(cmd)
                || crate::local::built_in_check(cmd)
                || diagnostic(cmd)
                || (permission_mode() == "unsafe" && single_delete(arg(args, "command")))
        }
        _ => false,
    }
}

pub(crate) fn unattended_command(cmd: &str) -> bool {
    simple_command(cmd)
}

pub(crate) fn diagnostic(cmd: &str) -> bool {
    if !cfg!(unix) || cmd.len() > 512 || !cmd.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
        return false;
    }
    if matches!(
        cmd,
        "nvidia-smi"
            | "nvidia-smi -L"
            | "lspci"
            | "lscpu"
            | "journalctl --disk-usage"
            | "nvidia-smi --query-gpu=name,memory.total,memory.used,memory.free --format=csv"
    ) {
        return true;
    }
    // Every stage consumes stdin only. Never allow sort -o, file operands,
    // arbitrary flags, substitutions or redirections.
    if cmd.contains('|') {
        let mut stages = cmd.split('|').map(str::trim);
        let first = stages.next().unwrap_or_default();
        if !disk_query(first) {
            return false;
        }
        let next = stages.next().unwrap_or_default();
        let next = if matches!(
            next,
            "sort -h" | "sort -hr" | "sort -rh" | "sort -nr" | "sort -rn"
        ) {
            let Some(after) = stages.next() else {
                return true;
            };
            after
        } else {
            next
        };
        let words = next.split_ascii_whitespace().collect::<Vec<_>>();
        let count = match words.as_slice() {
            ["head"] | ["tail"] => "10",
            ["head" | "tail", "-n", n] => n,
            ["head" | "tail", n] => n.strip_prefix('-').unwrap_or(""),
            _ => return false,
        };
        return stages.next().is_none()
            && count.bytes().all(|c| c.is_ascii_digit())
            && matches!(count.parse::<u16>(), Ok(1..=100));
    }
    if cmd.contains("&&") {
        return cmd.split("&&").count() <= 8
            && cmd.split("&&").map(str::trim).all(|part| {
                let first = part.split_ascii_whitespace().next().unwrap_or_default();
                part == "echo ---"
                    || disk_query(part)
                    || (matches!(
                        first,
                        "free" | "uname" | "uptime" | "lsblk" | "whoami" | "id" | "pwd"
                    ) && simple_command(part))
            });
    }
    disk_query(cmd)
}

fn disk_query(cmd: &str) -> bool {
    let mut words = cmd.split_ascii_whitespace();
    if !matches!(words.next(), Some("du" | "df")) {
        return false;
    }
    words.all(|w| {
        matches!(w, "--max-depth=1" | "--max-depth=2" | "--max-depth=3")
            || (w
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"./_-".contains(&b))
                && !w.starts_with("--")
                && !w
                    .split('/')
                    .any(|part| part.starts_with('.') && part != "."))
    })
}

// Never treat recursive removal, options, expansion or shell expressions as a single file.
fn single_delete(cmd: &str) -> bool {
    removal_target(cmd).is_some_and(ordinary_path)
}

pub(crate) fn removal_target(cmd: &str) -> Option<&str> {
    if !cfg!(unix)
        || !cmd
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ./_-".contains(&b))
    {
        return None;
    }
    let words = cmd.split_ascii_whitespace().collect::<Vec<_>>();
    let ["rm" | "unlink" | "rmdir", path] = words.as_slice() else {
        return None;
    };
    (!path.starts_with('-') && !matches!(*path, "/" | "." | "..")).then_some(*path)
}

fn ordinary_path(name: &str) -> bool {
    let path = super::expand(name);
    if super::private(&path)
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return false;
    }
    for ancestor in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        match ancestor.symlink_metadata() {
            Ok(m) if m.is_symlink() || (!m.is_file() && !m.is_dir()) => return false,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return false,
            _ => (),
        }
    }
    true
}

fn simple_command(cmd: &str) -> bool {
    if !cmd
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" ./_-:".contains(&b))
    {
        return false;
    }
    let mut words = cmd.split_whitespace();
    let program = words.next().unwrap_or_default();
    if words.clone().any(|w| {
        matches!(
            w.to_ascii_lowercase().as_str(),
            "sudo" | "runas" | "administrator"
        )
    }) {
        return false;
    }
    match program {
        "df" | "free" | "uptime" | "uname" | "sw_vers" | "ls" | "pwd" | "whoami" | "id" | "du"
        | "lsblk" | "Get-PSDrive" | "Get-Volume" | "Get-ComputerInfo" | "Get-Process" => true,
        "hostname" => matches!(words.collect::<Vec<_>>().as_slice(), [] | ["-I"]),
        "mkdir" | "touch" | "cp" | "mv" => {
            words.clone().next().is_some()
                && words.all(|w| {
                    !w.starts_with('-')
                        && !w.contains(':')
                        && !matches!(w, "/" | "." | "..")
                        && ordinary_path(w)
                })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explanations() {
        let (s, r) = describe("LC_ALL=C df -h | grep 'a;b' && sudo apt install app; rm old");
        assert_eq!(r, Risk::Password);
        assert!(
            s.contains("disk space")
                && s.contains("Installs")
                && s.contains("Deletes")
                && !s.contains("program b")
        );
        assert_eq!(describe("Get-ChildItem | Remove-Item").1, Risk::Deletes);
        assert_eq!(describe("df > log").1, Risk::Changes);
        assert_eq!(
            describe("curl https://example.org/a").0,
            "Sends a request to example.org"
        );
        assert_eq!(describe("mystery").1, Risk::Unknown);
    }
    #[test]
    fn diagnostic_boundaries() {
        for cmd in [
            "du -xhd1 /var | sort -hr | head -n 10",
            "du -xh --max-depth=1 /var | sort -h",
            "df -h / && free -h && uptime",
            "nvidia-smi",
            "journalctl --disk-usage",
        ] {
            assert_eq!(diagnostic(cmd), cfg!(unix), "{cmd}");
        }
        for cmd in [
            "du / | sort -o target",
            "df | head -n 1 file",
            "du / | sort -hr | head -1 | sh",
            "df -h / && rm file",
            "df || free",
            "df && sudo id",
            "du / | head -1 > file",
            "du / | head -1\nrm file",
            "du / | head $(id)",
            "nvidia-smi -pl 100",
            "du /home/user/.ssh | sort -h",
            "du / | sort -hr | tail -0",
        ] {
            assert!(!diagnostic(cmd), "{cmd}");
        }
    }
    #[test]
    fn auto_boundaries() {
        assert_eq!(single_delete("rm example.txt"), cfg!(unix));
        for cmd in [
            "rm -rf folder",
            "rm ~/.ssh/key",
            "rm *.txt",
            "rm .env",
            "rm a; rm b",
            "rm /",
            "rm ../a",
        ] {
            assert!(!single_delete(cmd));
        }
        assert!(simple_command("df -h /"));
        for c in [
            "sudo df",
            "df; reboot",
            "rm notes.txt",
            "rm -rf /",
            "rm -r ~",
            "rm -rf *",
            "dd of=/dev/sda",
            "mkfs.ext4 /dev/sda",
            "format C:",
            "shutdown",
            "chmod -R 777 /",
            "chown -R x /",
            "Start-Process -Verb RunAs",
            "ls $(reboot)",
            "ls | sh",
        ] {
            assert!(!simple_command(c), "{c}");
        }
        assert_ne!(
            auto_warning("server:small-1.7b"),
            auto_warning("server:qwen4-35b-a3b")
        );
    }
}
