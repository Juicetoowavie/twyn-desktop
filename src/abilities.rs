//! Per-tool decisions shared by the model's tool list and the execution boundary.
use crate::{store, tools};
use anyhow::{Result, ensure};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::RwLock};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    Ask,
    Automatic,
}

type Rules = BTreeMap<String, Mode>;
static RULES: RwLock<Rules> = RwLock::new(BTreeMap::new());

pub fn load(db: &Connection) {
    let saved = store::get(db, "abilities");
    let rules = match saved {
        None => Rules::new(),
        Some(s) => serde_json::from_str(&s)
            .unwrap_or_else(|_| tools::names().map(|n| (n.to_owned(), Mode::Off)).collect()),
    };
    *RULES.write().unwrap() = rules;
}

pub fn mode(name: &str) -> Mode {
    let saved = RULES.read().unwrap().get(name).copied();
    match name {
        "schedule" => saved.unwrap_or(Mode::Ask),
        "run_command" | "write_file" if !tools::auto() && saved != Some(Mode::Off) => Mode::Ask,
        _ => saved.unwrap_or(Mode::Automatic),
    }
}

/// `twyn ask --yes` only covers ordinary commands and writes. A saved
/// request for individual review takes precedence over the command-line flag.
pub(crate) fn unattended(name: &str, args: &serde_json::Value) -> bool {
    !matches!(RULES.read().unwrap().get(name), Some(Mode::Ask | Mode::Off))
        && match name {
            "run_command" => tools::unattended_command(tools::arg(args, "command")),
            "write_file" => tools::automatic(name, args),
            _ => false,
        }
}

#[test]
fn unattended_only_covers_simple_operations() {
    use serde_json::json;
    assert!(unattended("run_command", &json!({"command":"df -h /"})));
    for command in ["sudo id", "rm example.txt", "df; ls", "du / | sort -hr"] {
        assert!(!unattended("run_command", &json!({"command":command})));
    }
    assert!(!unattended("write_file", &json!({"path":".env"})));
    assert!(!unattended("schedule", &json!({})));
}

pub fn set(db: &Connection, name: &str, mode: Mode) -> Result<()> {
    ensure!(tools::is_tool(name), "Unknown ability");
    if mode == Mode::Automatic {
        ensure!(name != "schedule", "New routines always need approval.");
        ensure!(
            !matches!(name, "run_command" | "write_file") || tools::auto(),
            "Enable Auto mode in Settings first."
        );
    }
    let mut rules = RULES.write().unwrap();
    let mut next = rules.clone();
    next.insert(name.into(), mode);
    store::set(db, "abilities", &serde_json::to_string(&next)?)?;
    *rules = next;
    Ok(())
}

pub fn enabled(name: &str) -> bool {
    crate::lockdown::allows_tool(name) && mode(name) != Mode::Off
}

/// Instruction-only skills. Activation is explicit, and never changes permissions.
#[derive(Serialize, Deserialize, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub text: String,
    pub enabled: bool,
}

pub fn parse(raw: &str) -> Result<Skill> {
    ensure!(raw.len() <= 8192, "Choose a SKILL.md under 8 KB.");
    let normalized = raw.replace("\r\n", "\n");
    let (head, text) = normalized
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .ok_or_else(|| anyhow::anyhow!("Expected a SKILL.md header and instructions."))?;
    let field = |key: &str| {
        head.lines()
            .find_map(|s| s.strip_prefix(key))
            .unwrap_or("")
            .trim()
            .trim_matches(['\'', '"'])
            .to_owned()
    };
    let name = field("name:");
    let description = field("description:");
    ensure!(
        (1..=64).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "Use a lowercase skill name with letters, numbers or hyphens."
    );
    ensure!(
        !description.is_empty() && !text.trim().is_empty(),
        "Include a description and instructions."
    );
    Ok(Skill {
        name,
        description,
        text: text.trim().into(),
        enabled: false,
    })
}

pub fn skills(db: &Connection) -> Result<Vec<Skill>> {
    Ok(serde_json::from_str(
        &store::get(db, "skills").unwrap_or_else(|| "[]".into()),
    )?)
}

pub fn update_skill(db: &Connection, action: &str, value: &str) -> Result<()> {
    let mut list = skills(db)?;
    if action == "import" {
        let skill = parse(value)?;
        ensure!(
            list.len() < 64 && !list.iter().any(|s| s.name == skill.name),
            "Remove a skill or choose a different name."
        );
        list.push(skill);
    } else {
        let i = list
            .iter()
            .position(|s| s.name == value)
            .ok_or_else(|| anyhow::anyhow!("Skill not found"))?;
        match action {
            "remove" => {
                list.remove(i);
            }
            "on" | "off" => list[i].enabled = action == "on",
            _ => anyhow::bail!("Unknown skill action"),
        }
    }
    store::set(db, "skills", &serde_json::to_string(&list)?)
}

#[test]
fn skill_starts_disabled() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE kv(k TEXT PRIMARY KEY,v TEXT)")
        .unwrap();
    let raw = "---\r\nname: brief\r\ndescription: Summarize\r\n---\r\nUse three lines.";
    assert!(!parse(raw).unwrap().enabled);
    assert!(parse("../bad").is_err());
    update_skill(&db, "import", raw).unwrap();
    assert!(update_skill(&db, "import", raw).is_err());
    update_skill(&db, "on", "brief").unwrap();
    assert!(skills(&db).unwrap()[0].enabled);
}
