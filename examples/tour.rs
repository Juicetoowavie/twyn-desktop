//! Print the same film plan used by the desktop and terminal.
use std::io::{self, Read};
fn main() -> anyhow::Result<()> {
    let mut description = String::new();
    io::stdin().read_to_string(&mut description)?;
    let scenes = if description.trim().is_empty() {
        &*twyn::tour::SCENES
    } else {
        &twyn::tour::generate(&description)
    };
    println!("{}", serde_json::to_string(scenes)?);
    Ok(())
}
