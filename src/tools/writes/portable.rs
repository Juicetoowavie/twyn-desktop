//! Without descriptor-relative replacement and ACL preservation, only publish
//! new files, exclusively, in existing folders without reparse points.
use super::*;
use std::{fs, io::ErrorKind};

pub(super) struct Destination;
pub(super) struct Stage {
    pub(super) file: File,
    path: PathBuf,
}

impl Drop for Stage {
    fn drop(&mut self) {
        if check_parent(&self.path).is_ok() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn check_parent(path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::path::Prefix;
        ensure!(
            matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_))),
            "Use a local drive path."
        );
        for c in path.components() {
            if let Component::Normal(part) = c {
                let s = part.to_string_lossy();
                ensure!(
                    !s.contains(':') && !s.ends_with([' ', '.']),
                    "Unsupported Windows path."
                );
            }
        }
    }
    for dir in path.parent().unwrap().ancestors() {
        let m = dir.symlink_metadata()?;
        ensure!(
            m.is_dir() && !m.is_symlink(),
            "Use an existing folder without links."
        );
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                m.file_attributes() & 0x400 == 0,
                "Reparse points are unsupported."
            );
        }
    }
    Ok(())
}

impl Destination {
    pub(super) fn review(path: &Path) -> Result<(Self, Option<String>)> {
        check_parent(path)?;
        ensure!(
            path.symlink_metadata()
                .is_err_and(|e| e.kind() == ErrorKind::NotFound),
            "Safe replacement is unavailable on this platform. Choose a new file name."
        );
        Ok((Self, None))
    }

    pub(super) fn stage(&self, path: &Path, name: &str) -> Result<Stage> {
        Self::review(path)?;
        let path = path.with_file_name(name);
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Stage { file, path })
    }

    pub(super) fn permissions(&self, _: &File) -> Result<()> {
        Ok(())
    }

    pub(super) fn publish(
        &self,
        path: &Path,
        stage: &Stage,
        verified: &fs::Metadata,
        _: Option<&str>,
    ) -> Result<()> {
        Self::review(path)?;
        let current = stage.path.symlink_metadata()?;
        ensure!(
            current.is_file()
                && current.len() == verified.len()
                && current.modified()? == verified.modified()?,
            "{CHANGED}"
        );
        ensure!(
            crate::abilities::enabled("write_file"),
            "File writing is disabled."
        );
        fs::hard_link(&stage.path, path)?;
        Ok(())
    }
}
