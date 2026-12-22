//! A release has one offline storyboard and one acknowledgement across interfaces.
use crate::{
    changelog::{self, VERSION},
    store,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visual {
    Orbit,
    Globe,
    Pulse,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Demo {
    Research,
    Lockdown,
    Approval,
    Abilities,
    Debug,
    Sound,
    Activity,
    Navigate,
    Highlight,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub visual: Visual,
    pub demo: Demo,
    pub title: String,
    pub detail: String,
    pub duration_ms: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<String>,
}

pub static SCENES: LazyLock<Vec<Scene>> = LazyLock::new(|| {
    changelog::newest()
        .map(|(_, notes)| generate(notes))
        .unwrap_or_default()
});

fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let prefix: String = text.chars().take(limit - 1).collect();
    format!(
        "{}…",
        prefix.rsplit_once(' ').map_or(prefix.as_str(), |(s, _)| s)
    )
}

// Only the shipped illustration library can supply actions. Release text is
// never evaluated as code, opened as a URL or sent to the model.
fn scene(note: &str) -> Scene {
    use Demo::*;
    use Visual::*;
    let lower = note.to_lowercase();
    let has = |terms: &[&str]| terms.iter().any(|s| lower.contains(s));
    let (demo, visual, name, hint) = if has(&[
        "removed ",
        "no longer ",
        "disabled ",
        "deprecated ",
        "fixed ",
        "fixes ",
    ]) {
        (Highlight, Orbit, "", "")
    } else if has(&[
        "web research",
        "deep research",
        "research depth",
        "quick, standard",
    ]) {
        (
            Research,
            Globe,
            "Choose how deep to go",
            "In Settings → General, choose Quick, Standard or Deep under Web research.",
        )
    } else if has(&["lockdown"]) {
        (
            Lockdown,
            Orbit,
            "Go offline",
            "Turn on Lockdown in Settings → Access to use installed models and pause online tools.",
        )
    } else if has(&["hud", "worldpapers"]) && has(&["approv", "permission", "decline"]) {
        (
            Approval,
            Orbit,
            "Review it right here",
            "Check the action in the Worldpapers HUD. Allow it once or decline to stop.",
        )
    } else if lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == "abilities")
    {
        (
            Abilities,
            Globe,
            "Choose what Twyn can do",
            "Open Abilities and choose Ask first to review a tool before it runs.",
        )
    } else if has(&["debug drawer", "ctrl+d"]) {
        (
            Debug,
            Pulse,
            "Look under the hood",
            "Press Ctrl+D in a chat to see speed, memory and the steps Twyn took.",
        )
    } else if has(&["settings → sound", "sound settings", "background ambience"]) {
        (
            Sound,
            Pulse,
            "Set the mood",
            "Open Settings → Sound & display to adjust the background ambience.",
        )
    } else if has(&[
        "becomes a globe",
        "turns into a globe",
        "activity morph",
        "changes shape",
    ]) {
        (
            Activity,
            Globe,
            "Watch Twyn work",
            "Look for a globe during web searches and a page when Twyn reads a file.",
        )
    } else if note.contains('→')
        && let Some((path, description)) = note.split_once(": ")
        && !description.trim().is_empty()
        && (2..=4).contains(&path.split('→').count())
        && path
            .split('→')
            .all(|step| (1..=32).contains(&step.trim().chars().count()))
    {
        (
            Navigate,
            Orbit,
            path.rsplit('→').next().unwrap_or_default().trim(),
            description,
        )
    } else {
        (Highlight, Orbit, "", "")
    };
    let (title, detail) = if demo == Highlight {
        let (head, body) = note
            .split_once(": ")
            .or_else(|| note.split_once(". "))
            .unwrap_or(("What’s new", note));
        if head.trim().is_empty() || head.chars().count() > 45 || body.is_empty() {
            ("What’s new", note)
        } else {
            (head, body)
        }
    } else {
        (name, hint)
    };
    let detail = shorten(detail, 155);
    let duration_ms = match demo {
        Research | Abilities => 7600,
        Approval => 8300,
        Lockdown | Sound => 6800,
        Navigate => 7800,
        Activity | Debug => 7100,
        Highlight => (3200 + detail.split_whitespace().count() * 260).clamp(6000, 9200),
    };
    let steps = if demo == Navigate {
        note.split_once(": ")
            .unwrap()
            .0
            .split('→')
            .map(|step| step.trim().to_owned())
            .collect()
    } else {
        Vec::new()
    };
    Scene {
        demo,
        visual,
        title: shorten(title, 45),
        detail,
        duration_ms,
        steps,
    }
}

/// Compile a plain description or Markdown release bullets into a short film.
pub fn generate(notes: &str) -> Vec<Scene> {
    let mut bullets = Vec::<String>::new();
    let mut plain = Vec::new();
    for line in notes.lines() {
        let s = line.trim();
        if s == "Good to know:"
            || (s.starts_with("## ") && (!plain.is_empty() || !bullets.is_empty()))
        {
            break;
        }
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if let Some(body) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
            bullets.push(body.into());
        } else if line.starts_with(char::is_whitespace)
            && let Some(last) = bullets.last_mut()
        {
            last.push(' ');
            last.push_str(s);
        } else {
            plain.push(s.to_owned());
        }
    }
    if bullets.is_empty() {
        bullets = plain
            .iter()
            .flat_map(|line| line.split(". ").map(str::to_owned))
            .collect();
    }
    let mut shots = Vec::<Scene>::new();
    let mut extras = Vec::new();
    for text in bullets {
        let note = text.replace("**", "").replace('`', "");
        if note.trim().is_empty() {
            continue;
        }
        let shot = scene(note.trim());
        if shot.demo == Demo::Highlight {
            extras.push(shot);
        } else if !shots
            .iter()
            .any(|s| s.demo == shot.demo && s.steps == shot.steps)
        {
            shots.push(shot);
        }
    }
    // Prefer demonstrations; use short title cards to fill a sparse update.
    if shots.len() < 3 {
        shots.extend(extras.into_iter().take(3 - shots.len()));
    }
    shots.truncate(3);
    shots
}

pub fn pending(db: &Connection) -> bool {
    !SCENES.is_empty()
        && store::get(db, "intro_seen").is_some()
        && store::get(db, &format!("tour:{VERSION}")).is_none()
}

pub fn dismiss(db: &Connection) -> anyhow::Result<()> {
    store::set(db, &format!("tour:{VERSION}"), "1")
}

#[test]
fn release_storyboard_is_valid() {
    let scenes = &*SCENES;
    assert!((1..=3).contains(&scenes.len()));
    for scene in scenes {
        assert!((1..=45).contains(&scene.title.trim().chars().count()));
        assert!((1..=155).contains(&scene.detail.trim().chars().count()));
    }
}

#[test]
fn descriptions_generate_bounded_distinct_demos() {
    let shots = generate(
        "- **Web research**: Quick, Standard or Deep\n- Deep research\n- HUD\n  approvals\n- Lockdown\n- Abilities\n- Debug drawer\n- Sound settings\nGood to know:\n- internal",
    );
    assert_eq!(
        shots.iter().map(|s| s.demo).collect::<Vec<_>>(),
        [Demo::Research, Demo::Approval, Demo::Lockdown]
    );
    assert!(generate("").is_empty());
    assert_eq!(
        generate("Fixed Lockdown indicator")[0].demo,
        Demo::Highlight
    );
    assert_eq!(generate("Notes: Custom labels")[0].detail, "Custom labels");
    assert_eq!(generate("Lockdown is here. Try Deep research.").len(), 2);
    let steps = generate("## Preview\n- Settings → Display → Text size: Enlarge replies.");
    assert_eq!(steps[0].steps, ["Settings", "Display", "Text size"]);
    assert_eq!(
        generate("- Chat → Export: Save it\n- Chat → Share: Send it").len(),
        2
    );
    assert!(generate(&"長".repeat(500))[0].detail.chars().count() <= 155);
}

#[test]
fn existing_profiles_see_the_tour_once() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE kv(k TEXT PRIMARY KEY,v TEXT)")
        .unwrap();
    assert!(!pending(&db));
    store::set(&db, "intro_seen", "1").unwrap();
    store::set(&db, "tour:previous", "1").unwrap();
    assert_eq!(pending(&db), !SCENES.is_empty());
    dismiss(&db).unwrap();
    assert!(!pending(&db));
}
