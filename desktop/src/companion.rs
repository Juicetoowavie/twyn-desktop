//! Worldpapers owns the object, input, rendering and HUD. Twyn only answers
//! private session-bus messages from the Cinnamon process hosting that object.
use crate::{Res, text};
#[cfg(target_os = "linux")]
use gtk::{gio, gio::prelude::*, glib};
use serde_json::{Value, json};

#[cfg(target_os = "linux")]
const UUID: &str = "twyn@worldpapers";

// Share the app's own physics and sound with the Cinnamon process. Only the
// current user's runtime directory is used. No model or chat data goes here.
#[cfg(target_os = "linux")]
fn assets() -> Res<()> {
    let dir = glib::user_runtime_dir().join("twyn-worldpapers");
    std::fs::create_dir_all(&dir).map_err(text)?;
    glib::file_set_contents(dir.join("twynSpin.js"), include_bytes!("../ui/spin.js"))
        .map_err(text)?;
    glib::file_set_contents(dir.join("twynText.js"), include_bytes!("../ui/text.js"))
        .map_err(text)?;
    glib::file_set_contents(
        dir.join("touch.wav"),
        include_bytes!("../ui/sounds/touch.wav"),
    )
    .map_err(text)
}

#[tauri::command]
pub fn world_volume(volume: f64) -> Res<()> {
    if twyn::lockdown::enabled() {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let dir = glib::user_runtime_dir().join("twyn-worldpapers");
        if dir.is_dir() {
            let gain = (volume.clamp(0., 1.) * 0.5 * 65536.).round() as u32;
            glib::file_set_contents(dir.join("volume"), gain.to_string().as_bytes())
                .map_err(text)?;
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = volume;
    Ok(())
}

#[cfg(target_os = "linux")]
fn cinnamon() -> Option<gio::Settings> {
    if !std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_lowercase()
        .contains("cinnamon")
    {
        return None;
    }
    let schemas = gio::SettingsSchemaSource::default()?;
    schemas.lookup("org.cinnamon", true)?;
    schemas.lookup("org.cinnamon.desktop.background", true)?;
    Some(gio::Settings::new("org.cinnamon"))
}

#[cfg(target_os = "linux")]
fn active() -> Option<String> {
    let data = glib::home_dir().join(".local/share");
    let root = data.join("worldpaper");
    let bg = gio::Settings::new("org.cinnamon.desktop.background");
    let photo = gio::File::for_uri(&bg.string("picture-uri")).path()?;
    let folder = photo.parent()?.canonicalize().ok()?;
    if folder.parent()? != root.join("presets").canonicalize().ok()? {
        return None;
    }
    let key = folder.file_name()?.to_str()?;
    let selected: Value =
        serde_json::from_slice(&std::fs::read(root.join("active.json")).ok()?).ok()?;
    if selected["world"] != key || key.starts_with('.') || !photo.is_file() {
        return None;
    }
    let collision: Value =
        serde_json::from_slice(&std::fs::read(folder.join("collision.json")).ok()?).ok()?;
    if !collision["floor"].is_object() || !collision["depthGrid"]["data"].is_array() {
        return None;
    }
    Some(key.into())
}

#[tauri::command]
pub fn scene() -> Value {
    let preview = cfg!(debug_assertions) && std::env::var_os("TWYN_PREVIEW").is_some();
    if twyn::lockdown::enabled() {
        return json!({"lockdown": true, "preview":preview});
    }
    let mut info = json!({"preview":preview});
    #[cfg(target_os = "linux")]
    if let Some(settings) = cinnamon() {
        let data = glib::home_dir().join(".local/share");
        let desk = data.join("cinnamon/desklets");
        info["installed"] = json!(data.join("worldpaper/manager.py").is_file());
        let bundled = data.join("worldpaper/cinnamon-runtime").join(UUID);
        let installed = desk.join(UUID);
        let available = |dir: &std::path::Path| {
            ["metadata.json", "desklet.js", "glass.glsl"]
                .iter()
                .all(|f| dir.join(f).is_file())
        };
        info["link"] = json!(!installed.exists() && available(&bundled));
        info["runtime"] = json!(
            [
                "worldSpace.js",
                "worldSun.js",
                "worldGroundPhysics.js",
                "worldMaterial.js",
                "worldTooltip.js"
            ]
            .iter()
            .all(|f| desk.join(f).is_file())
                && (available(&installed) || info["link"] == true)
        );
        info["world"] = json!(active());
        info["enabled"] = json!(
            settings
                .strv("enabled-desklets")
                .iter()
                .any(|row| row.starts_with("twyn@worldpapers:"))
        );
    }
    info
}

#[tauri::command]
pub fn set_world(window: tauri::WebviewWindow, enable: bool) -> Res<()> {
    twyn::lockdown::require_online().map_err(text)?;
    #[cfg(target_os = "linux")]
    {
        let settings = cinnamon().ok_or("Open Worldpapers on Cinnamon first.")?;
        let mut rows: Vec<String> = settings
            .strv("enabled-desklets")
            .iter()
            .map(ToString::to_string)
            .collect();
        let old = rows.len();
        rows.retain(|r| !r.starts_with("twyn@worldpapers:"));
        if enable {
            assets()?;
            let info = scene();
            if info["runtime"] != true || !info["world"].is_string() {
                return Err("Apply a scanned Worldpapers world first.".into());
            }
            if info["link"] == true {
                let data = glib::home_dir().join(".local/share");
                std::os::unix::fs::symlink(
                    data.join("worldpaper/cinnamon-runtime").join(UUID),
                    data.join("cinnamon/desklets").join(UUID),
                )
                .map_err(text)?;
            }
            if old == rows.len() {
                let id = settings.int("next-desklet-id");
                settings.set_int("next-desklet-id", id + 1).map_err(text)?;
                rows.push(format!("{UUID}:{id}:0:0"));
                settings.set_strv("enabled-desklets", rows).map_err(text)?;
            }
            window.minimize().map_err(text)?;
        } else if old != rows.len() {
            settings.set_strv("enabled-desklets", rows).map_err(text)?;
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (window, enable);
        Err("Worldpapers requires Cinnamon.".into())
    }
}

#[tauri::command]
pub fn open_worldpapers() -> Res<()> {
    twyn::lockdown::require_online().map_err(text)?;
    if cfg!(target_os = "linux")
        && std::process::Command::new("gtk-launch")
            .arg("worldpaper")
            .status()
            .map_err(text)?
            .success()
    {
        Ok(())
    } else {
        Err("Open Worldpapers from your applications menu.".into())
    }
}

#[cfg(target_os = "linux")]
pub fn animate(tool: twyn::tools::ToolKind) {
    use glib::variant::ToVariant;
    if twyn::lockdown::enabled()
        || !cinnamon().is_some_and(|s| {
            s.strv("enabled-desklets")
                .iter()
                .any(|r| r.starts_with("twyn@worldpapers:"))
        })
    {
        return;
    }
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        // Mirror only the type of activity, never chat text, filenames or arguments.
        let _ = bus.emit_signal(
            Some("org.Cinnamon"),
            "/chat/twyn/Worldpapers",
            "chat.twyn.Worldpapers",
            "Activity",
            Some(&(json!(tool).as_str().unwrap_or("other"),).to_variant()),
        );
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq)]
enum Choice {
    Allow,
    Decline,
    Review,
}

#[cfg(target_os = "linux")]
fn decision(value: &str, pending: u64, password: bool) -> Option<Choice> {
    let (action, id) = value.split_once(':')?;
    if id != pending.to_string() {
        return None;
    }
    match action {
        "allow" if !password => Some(Choice::Allow),
        "review" if password => Some(Choice::Review),
        "decline" => Some(Choice::Decline),
        _ => None,
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn hud_decisions_are_scoped_and_never_supply_a_password() {
    assert_eq!(decision("allow:41", 42, false), None);
    assert_eq!(decision("allow:42", 42, true), None);
    assert_eq!(decision("review:42", 42, true), Some(Choice::Review));
    assert_eq!(decision("allow:42", 42, false), Some(Choice::Allow));
    assert_eq!(decision("decline:42", 42, true), Some(Choice::Decline));
    assert_eq!(decision("allow:42:extra", 42, false), None);
}

#[cfg(target_os = "linux")]
pub fn connect(t: std::sync::Arc<crate::Twyn>, app: tauri::AppHandle) {
    use crate::state::RunEvent;
    use glib::variant::ToVariant;
    use tauri::{Emitter, Manager};
    if cinnamon().is_none() {
        return;
    }
    if !twyn::lockdown::enabled()
        && let Err(e) = assets()
    {
        twyn::log_error(&anyhow::anyhow!("Worldpapers: {e}"));
    }
    const BUS: &str = "chat.twyn.Worldpapers";
    const PATH: &str = "/chat/twyn/Worldpapers";
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return;
    };
    gio::bus_own_name_on_connection(
        &bus,
        BUS,
        gio::BusNameOwnerFlags::DO_NOT_QUEUE,
        |_, _| {},
        |_, _| {},
    );
    type Pending = (u64, bool, tokio::sync::oneshot::Sender<Choice>);
    let current = std::sync::Arc::new(tokio::sync::Mutex::new((String::new(), None::<Pending>)));
    bus.signal_subscribe(
        Some("org.Cinnamon"),
        Some(BUS),
        None,
        Some(PATH),
        None,
        gio::DBusSignalFlags::NONE,
        move |bus, from, _, _, signal, params| {
            if twyn::lockdown::enabled() {
                return;
            }
            let Some((id, question)) = params.get::<(String, String)>() else {
                return;
            };
            let current = current.clone();
            if matches!(signal, "Cancel" | "Decision") {
                let cancel = signal == "Cancel";
                if !cancel
                    && (active().is_none()
                        || !cinnamon().is_some_and(|s| {
                            s.strv("enabled-desklets")
                                .iter()
                                .any(|r| r.starts_with("twyn@worldpapers:"))
                        }))
                {
                    return;
                }
                let t = t.clone();
                tauri::async_runtime::spawn(async move {
                    let mut active = current.lock().await;
                    if id.is_empty() || active.0 != id {
                        return;
                    }
                    if cancel {
                        active.1 = None;
                        t.stop_hud();
                    } else if let Some((pending, password, _)) = &active.1
                        && let Some(choice) = decision(&question, *pending, *password)
                        && let Some((_, _, tx)) = active.1.take()
                    {
                        let _ = tx.send(choice);
                    }
                });
                return;
            }
            if signal != "Ask"
                || id.is_empty()
                || question.trim().is_empty()
                || question.len() > 4096
                || id.len() > 80
                || active().is_none()
                || !cinnamon().is_some_and(|s| {
                    s.strv("enabled-desklets")
                        .iter()
                        .any(|r| r.starts_with("twyn@worldpapers:"))
                })
            {
                return;
            }
            let (bus, from, t, app) = (bus.clone(), from.to_owned(), t.clone(), app.clone());
            tauri::async_runtime::spawn(async move {
                let send = |signal: &str, message: &str| {
                    if twyn::lockdown::enabled() {
                        return;
                    }
                    let _ = bus.emit_signal(
                        Some(&from),
                        PATH,
                        BUS,
                        signal,
                        Some(&(id.as_str(), message).to_variant()),
                    );
                };
                let mut guard = current.lock().await;
                if !guard.0.is_empty() {
                    return send("Answer", "I'm still answering. Try again in a moment.");
                }
                let mut events = match t.send_hud(&app, question) {
                    Ok(rx) => rx,
                    Err(e) => return send("Answer", &e.to_string()),
                };
                guard.0 = id.clone();
                drop(guard);
                send("Progress", r#"{"kind":"thinking"}"#);
                let mut answer = "Stopped.".to_string();
                while let Some(event) = events.recv().await {
                    match event {
                        RunEvent::HudDone { text } => {
                            answer = text;
                            break;
                        }
                        RunEvent::Failed { message } => {
                            answer = message;
                            break;
                        }
                        RunEvent::Ask { id: key, .. } | RunEvent::Routine { id: key, .. } => {
                            let password = matches!(event, RunEvent::Ask { password: true, .. });
                            let (tx, rx) = tokio::sync::oneshot::channel();
                            current.lock().await.1 = Some((key, password, tx));
                            send(
                                "Progress",
                                &json!({"kind":"approval","prompt":event}).to_string(),
                            );
                            // A missing client, stale dialog or timeout never grants permission.
                            let choice =
                                tokio::time::timeout(std::time::Duration::from_secs(120), rx).await;
                            current.lock().await.1 = None;
                            if twyn::lockdown::enabled()
                                || !t.running()
                                || !matches!(choice, Ok(Ok(_)))
                            {
                                t.stop_hud();
                                answer = "Permission request closed. Nothing approved.".into();
                                break;
                            }
                            if !matches!(choice, Ok(Ok(Choice::Review))) {
                                let allow = matches!(choice, Ok(Ok(Choice::Allow)));
                                if matches!(event, RunEvent::Routine { .. }) {
                                    if let Err(e) = t.answer_routine(key, allow) {
                                        t.stop_hud();
                                        answer = e.to_string();
                                        break;
                                    }
                                } else {
                                    t.answer_ask(key, allow);
                                }
                            } else if let Some(window) = app.get_webview_window("main")
                                && window.show().is_ok()
                                && window.unminimize().is_ok()
                                && window.emit("world_approval", &event).is_ok()
                            {
                                let _ = window.set_focus();
                                send(
                                    "Progress",
                                    &json!({"kind":"password","pid":std::process::id()})
                                        .to_string(),
                                );
                            } else {
                                t.stop_hud();
                                answer =
                                    "Couldn’t open Twyn for approval. Nothing approved.".into();
                                break;
                            }
                        }
                        RunEvent::Tool { tool, phase, .. } => send(
                            "Progress",
                            &json!({"kind":"tool","tool":tool,"phase":phase}).to_string(),
                        ),
                        RunEvent::Reply { .. } | RunEvent::Clear | RunEvent::Waiting => {
                            send("Progress", &json!(event).to_string())
                        }
                        _ => {}
                    }
                }
                let _ = app.emit("world_approval", json!({"kind":"closed"}));
                current.lock().await.0.clear();
                send("Answer", &answer);
            });
        },
    );
}
