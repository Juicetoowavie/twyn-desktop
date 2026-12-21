//! Who your twyn is and who you are, as plain Markdown files on this computer:
//! `twyns/SOUL.md` (its name and personality, the same whichever model it runs on) and one
//! `ME.md` about the user that every model reads. Nothing here ever leaves the machine.
use crate::engine::data_dir;
use std::{path::PathBuf, sync::Mutex};

/// The model whose soul the conversation uses. Set by whoever starts the engine.
static ACTIVE: Mutex<String> = Mutex::new(String::new());

pub fn set_active(model: &str) {
    *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = model.to_string();
}

fn active() -> String {
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn soul_path(model: &str) -> PathBuf {
    // Ids like "tabbyapi:qwen4" become safe folder names.
    let folder: String = model
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || ".-_".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    data_dir().join("twyns").join(folder).join("SOUL.md")
}

/// Your twyn's soul: one twyn keeps its name and personality across model changes.
/// Older versions kept one soul per model (`twyns/<model>/SOUL.md`); the first time, the
/// one in use (or else the most recently named) is copied here, and the old files are kept.
fn soul() -> PathBuf {
    let shared = data_dir().join("twyns").join("SOUL.md");
    if shared.exists() {
        return shared;
    }
    let mine = soul_path(&active());
    let older = std::fs::read_dir(data_dir().join("twyns"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("SOUL.md"))
        .filter(|p| p.is_file())
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    if let Some(from) = Some(mine).filter(|p| p.is_file()).or(older) {
        let _ = std::fs::copy(from, &shared);
    }
    shared
}

pub fn me_path() -> PathBuf {
    data_dir().join("ME.md")
}

const ME_TEMPLATE: &str = "# Me\n\nName:\n\nAbout me:\n\nWho I want to become:\n\nHow I want to speak:\n\n## Things my twyn learned\n";

/// The user's page, created on first use so there is always something to edit.
pub fn me() -> String {
    std::fs::read_to_string(me_path()).unwrap_or_else(|_| ME_TEMPLATE.into())
}

static PROFILE: Mutex<()> = Mutex::new(());

pub fn save_me(text: &str) -> std::io::Result<()> {
    let _guard = PROFILE.lock().unwrap_or_else(|e| e.into_inner());
    write(&me_path(), text)
}

fn write(path: &PathBuf, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// The name the user gave their twyn, if any. The same on every model (`_model` is kept so
/// callers don't change if souls ever differ per model again).
pub fn name(_model: &str) -> Option<String> {
    let soul = std::fs::read_to_string(soul()).ok()?;
    soul.lines()
        .find_map(|l| l.strip_prefix("Name:"))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

/// Name your twyn (on every model), keeping anything else already written in its soul.
pub fn set_name(_model: &str, name: &str) -> std::io::Result<()> {
    let path = soul();
    let soul = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        "# Soul\n\nName:\n\nPersonality: warm, curious and direct. Short answers, \
         plain words, a little playful.\n"
            .into()
    });
    let mut renamed = false;
    let mut out: Vec<String> = soul
        .lines()
        .map(|l| {
            if l.starts_with("Name:") && !renamed {
                renamed = true;
                format!("Name: {}", name.trim())
            } else {
                l.to_string()
            }
        })
        .collect();
    if !renamed {
        out.insert(0, format!("Name: {}", name.trim()));
    }
    write(&path, &(out.join("\n") + "\n"))
}

static SAVED: Mutex<Option<(std::time::Instant, String)>> = Mutex::new(None);
pub fn notice() -> Option<(f32, String)> {
    let saved = SAVED.lock().ok()?;
    let (when, name) = saved.as_ref()?;
    let age = when.elapsed().as_secs_f32();
    (age < 2.6).then(|| (age, name.clone()))
}
/// Keep the read, duplicate check and write together across background passes and tools.
/// Only a newly persisted fact should trigger a confirmation.
pub fn remember(said: &str, fact: &str) -> std::io::Result<bool> {
    if !crate::local::worth_remembering(said, fact) {
        return Ok(false);
    }
    let _guard = PROFILE.lock().unwrap_or_else(|e| e.into_inner());
    let path = me_path();
    let mut page = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ME_TEMPLATE.into(),
        Err(e) => return Err(e),
    };
    let before = page.clone();
    for part in facts(fact).into_iter().flatten() {
        add_fact(&mut page, part);
    }
    if page == before {
        return Ok(false);
    }
    write(&path, &page)?;
    let speaker = name(&active()).unwrap_or_else(|| "Twyn".into());
    *SAVED.lock().unwrap() = Some((std::time::Instant::now(), speaker));
    Ok(true)
}

pub(crate) fn facts(fact: &str) -> [Option<&str>; 2] {
    // Models sometimes put several facts on one line: "name: Sam, about me: hiking".
    let fact = fact.trim().trim_start_matches("- ").trim();
    if let Some(i) = fact
        .to_ascii_lowercase()
        .find("about me:")
        .filter(|&i| i > 0)
    {
        return [
            Some(fact[..i].trim().trim_end_matches([',', ';'])),
            Some(&fact[i..]),
        ];
    }
    [Some(fact), None]
}

fn add_fact(me: &mut String, fact: &str) {
    // Name and interests go in their own lines when they are still empty.
    for (key, prefix) in [("Name:", "name:"), ("About me:", "about me:")] {
        if let Some(value) = fact
            .to_lowercase()
            .strip_prefix(prefix)
            .map(|_| &fact[prefix.len()..])
            && let Some(line) = me.lines().find(|l| l.trim() == key)
        {
            *me = me.replacen(line, &format!("{key} {}", value.trim()), 1);
            return;
        }
    }
    if me.lines().any(|l| {
        l.trim()
            .trim_start_matches("- ")
            .trim_end_matches('.')
            .eq_ignore_ascii_case(fact.trim_end_matches('.'))
    }) {
        return;
    }
    if !me.ends_with('\n') {
        me.push('\n');
    }
    me.push_str(&format!("- {fact}\n"));
}

/// Whether the user's name is still unknown, so the twyn should ask for it.
fn knows_name(me: &str) -> bool {
    me.lines()
        .find_map(|l| l.strip_prefix("Name:"))
        .is_some_and(|n| !n.trim().is_empty())
}

/// The part of the system prompt that makes the conversation personal.
pub fn prompt() -> String {
    let model = active();
    let soul = std::fs::read_to_string(soul()).unwrap_or_default();
    let me = me();
    let mut out = String::new();
    match name(&model) {
        Some(n) => out += &format!("Your name is {n}. You run on Twyn, the user's local AI app.\n"),
        None => out += "Your name is Twyn.\n",
    }
    let rest: String = soul
        .lines()
        .filter(|l| !l.starts_with('#') && !l.starts_with("Name:") && !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !rest.is_empty() {
        out += &format!("{rest}\n");
    }
    for label in ["Who I want to become:", "How I want to speak:"] {
        if let Some(goal) = me
            .lines()
            .find_map(|l| l.trim().strip_prefix(label))
            .map(str::trim)
            .filter(|g| !g.is_empty())
        {
            out += &format!(
                "User aspiration ({label} {goal}). Model this style in your replies. When relevant, suggest one practical step. Never assume the goal is already achieved.\n"
            );
        }
    }
    let known: Vec<&str> = me
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty()
                && !t.starts_with('#')
                && !t.ends_with(':')
                && !t.starts_with("Who I want to become:")
                && !t.starts_with("How I want to speak:")
        })
        .collect();
    if known.is_empty() {
        out += "You don't know anything about the user yet. If they ask who they are, say you don't know yet and ask.\n";
    } else {
        out += &format!(
            "What the user told you about themselves (use it when they ask about themselves):\n{}\n",
            known.join("\n")
        );
    }
    out
}

/// The unseen request that has the twyn open a new chat in its own words.
pub fn opener() -> String {
    let me = me();
    let name = me
        .lines()
        .find_map(|l| l.strip_prefix("Name:"))
        .map(str::trim)
        .filter(|n| !n.is_empty());
    match name {
        None => "(The user just opened a new chat and you haven't met yet. Say hi in your own words, \
                 introduce yourself by name in one short sentence, then ask their name and what they like to do.)"
            .into(),
        Some(n) => format!(
            "(The user, {n}, just opened a new chat. Greet them by name in one short, warm sentence \
             and ask what you can help with today. Say nothing else.)"
        ),
    }
}

/// The closing instruction about getting to know the user. It goes last in the system
/// prompt, where small models pay the most attention.
/// `fresh` is true at the start of a conversation, the only time to ask who the user is.
pub fn closing(fresh: bool) -> String {
    if knows_name(&me()) || !fresh {
        "When the user shares something about themselves worth keeping, save it with the remember tool.".into()
    } else {
        "You haven't met the user yet: end this reply by warmly asking their name and what they like to do. \
         When they tell you, save it with the remember tool (like \"name: Sam\" or \"about me: loves hiking\")."
            .into()
    }
}

#[test]
fn remembering_fills_the_page() {
    let dir = std::env::temp_dir().join(format!("twyn-persona-{}", std::process::id()));
    crate::engine::TEST_HOME.with(|h| *h.borrow_mut() = Some(dir.clone()));
    set_active("test-model");
    assert!(closing(true).contains("asking their name"));
    assert!(!closing(false).contains("asking their name"));
    assert!(!remember("ok", "name: OK").unwrap());
    assert!(!remember("wyd?", "about me: enjoys chatting").unwrap());
    assert!(!me_path().exists());
    let said = "I'm Sam and I love hiking";
    assert!(remember(said, "name: Sam, about me: loves hiking").unwrap());
    assert!(!remember(said, "name: Sam, about me: loves hiking").unwrap());
    assert!(remember("I have a dog named Rex", "has a dog named Rex").unwrap());
    assert!(!remember("I have a dog named Rex", "- Has a dog named Rex.").unwrap());
    let me = me();
    assert!(
        me.contains("Name: Sam") && me.contains("About me: loves hiking"),
        "{me}"
    );
    assert_eq!(me.matches("Rex").count(), 1);
    set_name("test-model", "Nova").unwrap();
    set_name("test-model", "Orbit").unwrap();
    assert_eq!(name("test-model").as_deref(), Some("Orbit"));
    let p = prompt();
    assert!(p.contains("Your name is Orbit") && p.contains("Name: Sam"));
    assert!(!closing(true).contains("asking their name"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn one_name_across_models() {
    let dir = std::env::temp_dir().join(format!("twyn-soul-{}", std::process::id()));
    crate::engine::TEST_HOME.with(|h| *h.borrow_mut() = Some(dir.clone()));
    // An older install named the twyn on one model only.
    write(&soul_path("old-model"), "# Soul\n\nName: Pip\n").unwrap();
    set_active("new-model");
    assert_eq!(name("new-model").as_deref(), Some("Pip"));
    set_name("another-model", "Nova").unwrap();
    assert_eq!(name("new-model").as_deref(), Some("Nova"));
    assert!(soul_path("old-model").exists(), "old souls are kept");
    let _ = std::fs::remove_dir_all(&dir);
}
