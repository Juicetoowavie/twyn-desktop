//! A review owns the exact proposed text and the file version it would replace.
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Seek, Write},
    path::{Component, Path, PathBuf},
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::Destination;
#[cfg(not(unix))]
mod portable;
#[cfg(not(unix))]
use portable::Destination;

const MAX: usize = 4 * 1024 * 1024;
const CHANGED: &str = "The file or its folder changed since review. Review the change again.";

pub(crate) struct PreparedWrite {
    path: PathBuf,
    destination: Destination,
    before: Option<String>,
    text: String,
}

pub(crate) fn prepare_write(args: &Value) -> Result<PreparedWrite, String> {
    super::check("write_file", args)?;
    let name = super::arg(args, "path");
    let text = args["content"].as_str().ok_or("Missing file text")?;
    let path = super::expand(name);
    if name != args["path"].as_str().unwrap_or_default()
        || name.starts_with("~//")
        || name.ends_with('/')
        || name.ends_with("/.")
        || !path.is_absolute()
        || path.file_name().is_none()
        || path.components().any(|c| c == Component::ParentDir)
        || path.to_str().is_none_or(|p| p.chars().any(unsafe_char))
    {
        return Err(
            "Choose an unambiguous file path without parent traversal or control characters."
                .into(),
        );
    }
    if text.len() > MAX || text.contains('\0') {
        return Err("Only UTF-8 text up to 4 MiB without NUL bytes can be saved.".into());
    }
    let (destination, before) = Destination::review(&path).map_err(|e| e.to_string())?;
    Ok(PreparedWrite {
        path,
        destination,
        before,
        text: text.into(),
    })
}

pub(crate) async fn commit_write(plan: PreparedWrite) -> Result<String, String> {
    crate::lockdown::online(async { plan.save() })
        .await
        .and_then(|result| result)
        .map_err(|e| e.to_string())
}

impl PreparedWrite {
    pub(super) fn requires_confirmation(&self) -> bool {
        self.before.is_some() && self.text.trim().is_empty()
    }

    fn save(self) -> Result<String> {
        ensure!(
            crate::abilities::enabled("write_file"),
            "File writing is disabled."
        );
        let mut random = [0; 16];
        getrandom::fill(&mut random)
            .map_err(|_| anyhow::anyhow!("Cannot choose a staging name"))?;
        let name = format!(".twyn-{:032x}.tmp", u128::from_ne_bytes(random));
        let mut stage = self.destination.stage(&self.path, &name)?;
        let file = &mut stage.file;
        file.write_all(self.text.as_bytes())?;
        file.flush()?;
        self.destination.permissions(file)?;
        let verified = verify(file, &self.text)?;
        self.destination
            .publish(&self.path, &stage, &verified, self.before.as_deref())?;
        Ok(format!(
            "Saved {} ({} bytes)",
            self.path.display(),
            self.text.len()
        ))
    }

    pub(crate) fn preview(&self) -> String {
        let old = self.before.as_deref().unwrap_or_default();
        let mut out = if self.requires_confirmation() {
            format!(
                "WARNING: Blank replacement erases all previous contents ({} → {} bytes).",
                old.len(),
                self.text.len()
            )
        } else if self.before.is_none() {
            format!("New file ({} bytes).", self.text.len())
        } else if old == self.text {
            return "No text changes.".into();
        } else {
            format!("Replace file ({} → {} bytes).", old.len(), self.text.len())
        };
        if super::private(&self.path) {
            out.push_str(" Private file; text hidden.");
            return out;
        }
        // A single bounded hunk starts at the first difference, even on very long lines.
        let start = old
            .char_indices()
            .zip(self.text.chars())
            .take_while(|((_, a), b)| a == b)
            .last()
            .map_or(0, |((i, c), _)| i + c.len_utf8());
        let line = old[..start].bytes().filter(|&b| b == b'\n').count() + 1;
        let prefix = old[..start].rsplit('\n').next().unwrap_or_default();
        let col = prefix.chars().count();
        let context = prefix
            .char_indices()
            .rev()
            .take(12)
            .last()
            .map_or(start, |(i, _)| start - prefix.len() + i);
        if old != self.text {
            out.push_str(&format!(
                " First change at line {line}, column {}:",
                col + 1
            ));
            for (sign, s) in [('-', &old[context..]), ('+', &self.text[context..])] {
                let mut excerpt = String::new();
                for (i, c) in s.char_indices() {
                    if i >= start - context && excerpt.len() >= 160 {
                        excerpt.push('…');
                        break;
                    }
                    excerpt.extend(c.escape_debug());
                }
                out.push_str(&format!("\n{sign} \"{excerpt}\""));
            }
        }
        out
    }
}

fn verify(file: &mut File, expected: &str) -> Result<std::fs::Metadata> {
    file.sync_all()?;
    let verified = file.metadata()?;
    file.rewind()?;
    ensure!(
        read_text(file)? == expected,
        "Staged file verification failed."
    );
    Ok(verified)
}

fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn read_text(file: &mut File) -> Result<String> {
    let mut text = String::new();
    file.take(MAX as u64 + 1).read_to_string(&mut text)?;
    ensure!(
        text.len() <= MAX && !text.contains('\0'),
        "Only text files up to 4 MiB are supported."
    );
    Ok(text)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    };

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("twyn-write-{:x}", getrandom::u64().unwrap()));
            fs::create_dir(&dir).unwrap();
            crate::engine::TEST_HOME.with(|h| *h.borrow_mut() = Some(dir.clone()));
            Self(dir)
        }

        fn args(&self, text: &str) -> Value {
            json!({"path": self.0.join("notes"), "content":text})
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            crate::engine::TEST_HOME.with(|h| *h.borrow_mut() = None);
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[tokio::test]
    async fn create_then_replace_exact_bytes_and_mode() {
        let f = Fixture::new();
        let path = f.0.join("notes");
        let plan = prepare_write(&f.args(" é\n")).unwrap();
        assert!(!path.exists());
        assert!(commit_write(plan).await.unwrap().ends_with("(4 bytes)"));
        assert_eq!(fs::read(&path).unwrap(), " é\n".as_bytes());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
        let original = File::open(&path).unwrap();
        let plan = prepare_write(&f.args("new")).unwrap();
        commit_write(plan).await.unwrap();
        assert_ne!(
            original.metadata().unwrap().ino(),
            path.metadata().unwrap().ino()
        );
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o750);
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn concurrent_create_edit_and_replacement_survive() {
        let f = Fixture::new();
        let path = f.0.join("notes");
        for value in ["first", "other", "other"] {
            let plan = prepare_write(&f.args("proposal")).unwrap();
            let temp = f.0.join("replacement");
            if plan.before.as_deref() == Some(value) {
                fs::write(&temp, value).unwrap();
                fs::rename(&temp, &path).unwrap();
            } else {
                fs::write(&path, value).unwrap();
            }
            assert!(commit_write(plan).await.is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), value);
            assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
        }
    }

    #[test]
    fn verification_failure_keeps_original_and_cleans_stage() {
        let f = Fixture::new();
        let path = f.0.join("notes");
        fs::write(&path, b"original").unwrap();
        let plan = prepare_write(&f.args("complete")).unwrap();
        {
            let mut stage = plan.destination.stage(&path, ".fixture-stage").unwrap();
            stage.file.write_all(b"incomplete").unwrap();
            assert!(verify(&mut stage.file, &plan.text).is_err());
        }
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn competing_writers_cannot_both_publish() {
        let f = Fixture::new();
        let path = f.0.join("notes");
        fs::write(&path, b"original").unwrap();
        let plan = prepare_write(&f.args("proposal")).unwrap();
        let other = File::open(&path).unwrap();
        fs2::FileExt::try_lock_exclusive(&other).unwrap();
        assert!(commit_write(plan).await.is_err());
        assert_eq!(fs::read(path).unwrap(), b"original");
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn refuses_links_binary_and_redirected_parent() {
        let f = Fixture::new();
        let path = f.0.join("notes");
        fs::write(&path, b"a\0b").unwrap();
        assert!(prepare_write(&f.args("new")).is_err());
        fs::write(&path, b"text").unwrap();
        fs::hard_link(&path, f.0.join("hard")).unwrap();
        assert!(prepare_write(&f.args("new")).is_err());
        let folder = f.0.join("folder");
        fs::create_dir(&folder).unwrap();
        let args = json!({"path":folder.join("notes"), "content":"new"});
        let plan = prepare_write(&args).unwrap();
        fs::rename(&folder, f.0.join("old")).unwrap();
        symlink(&f.0, &folder).unwrap();
        assert!(commit_write(plan).await.is_err());
        assert!(prepare_write(&args).is_err());
        assert!(prepare_write(&json!({"path":folder, "content":"x"})).is_err());
        assert_eq!(fs::read(path).unwrap(), b"text");
    }

    #[test]
    fn bounded_diff_and_explicit_blank_approval() {
        let f = Fixture::new();
        let prefix = "same\n".repeat(500);
        fs::write(f.0.join("notes"), format!("{prefix}old")).unwrap();
        let text = format!("{prefix}new\x1b\u{202e}{}", "é".repeat(5000));
        let diff = prepare_write(&f.args(&text)).unwrap().preview();
        assert!(
            diff.contains("line 501") && diff.contains("- \"old") && diff.contains("+ \"new"),
            "{diff}"
        );
        assert!(diff.len() < 512 && !diff.contains(['\x1b', '\u{202e}']));
        for text in ["", " \n"] {
            let args = f.args(text);
            assert!(!crate::tools::automatic("write_file", &args));
            let plan = prepare_write(&args).unwrap();
            assert!(plan.requires_confirmation() && plan.preview().contains("WARNING"));
        }
    }
}
