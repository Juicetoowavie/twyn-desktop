//! Who your twyn is and who you are, as plain Markdown files on this computer:
//! `twyns/<model>/SOUL.md` per model (its name and personality) and one `ME.md` about the user
//! that every model reads. Nothing here ever leaves the machine.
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

pub fn me_path() -> PathBuf {
    data_dir().join("ME.md")
}

const ME_TEMPLATE: &str = "# Me\n\nName:\n\nAbout me:\n\nWho I want to become:\n\nHow I want to speak:\n\n## Things my twyn learned\n";

/// The user's page, created on first use so there is always something to edit.
pub fn me() -> String {
    std::fs::read_to_string(me_path()).unwrap_or_else(|_| ME_TEMPLATE.into())
}

pub fn save_me(text: &str) -> std::io::Result<()> {
    write(&me_path(), text)
}

fn write(path: &PathBuf, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// The name the user gave this model's twyn, if any.
pub fn name(model: &str) -> Option<String> {
    let soul = std::fs::read_to_string(soul_path(model)).ok()?;
    soul.lines()
        .find_map(|l| l.strip_prefix("Name:"))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

/// Give a model's twyn its name, keeping anything else already written in its soul.
pub fn set_name(model: &str, name: &str) -> std::io::Result<()> {
    let path = soul_path(model);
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
fn save_fact(text: &str) -> std::io::Result<()> {
    save_me(text)?;
    let speaker = name(&active()).unwrap_or_else(|| "Twyn".into());
    *SAVED.lock().unwrap() = Some((std::time::Instant::now(), speaker));
    Ok(())
}
/// Save something the user shared about themselves, under the twyn's notes in ME.md.
pub fn remember(fact: &str) -> std::io::Result<()> {
    // Models sometimes put several facts on one line: "name: Sam, about me: hiking".
    let low = fact.to_lowercase();
    if let Some(i) = low.find("about me:").filter(|&i| i > 0) {
        remember(fact[..i].trim().trim_end_matches([',', ';']))?;
        return remember(&fact[i..]);
    }
    let fact = fact.trim().trim_start_matches("- ");
    if fact.trim().is_empty() {
        return Ok(());
    }
    let mut me = me();
    // Name and interests go in their own lines when they are still empty.
    for (key, prefix) in [("Name:", "name:"), ("About me:", "about me:")] {
        if let Some(value) = fact
            .to_lowercase()
            .strip_prefix(prefix)
            .map(|_| &fact[prefix.len()..])
            && let Some(line) = me.lines().find(|l| l.trim() == key)
        {
            me = me.replacen(line, &format!("{key} {}", value.trim()), 1);
            return save_fact(&me);
        }
    }
    if me
        .lines()
        .any(|l| l.trim_start_matches("- ").eq_ignore_ascii_case(fact))
    {
        return Ok(());
    }
    if !me.ends_with('\n') {
        me.push('\n');
    }
    me += &format!("- {fact}\n");
    save_fact(&me)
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
    let soul = std::fs::read_to_string(soul_path(&model)).unwrap_or_default();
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
    remember("name: Sam, about me: loves hiking").unwrap();
    remember("has a dog named Rex").unwrap();
    remember("has a dog named Rex").unwrap();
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
