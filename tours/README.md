# Release tours

Write the update description in the newest `## <version>` section of `CHANGELOG.md`.
Give each change a bullet. Use the feature’s name and describe where to try it.
`Good to know:` ends the highlights. No separate storyboard file is required.
For new features, a bullet like `Settings → Display → Text size: Enlarge replies.`
animates the named steps without requiring new rendering code. Use two to four
short labels, copied from the actual interface.

`src/tour.rs` selects up to three distinct demonstrations, estimates reading
time and adds captioned highlights for short releases. `desktop/ui/film.js`
draws the scenes at a given time. Add a `Demo` and a matching illustration for
a new interaction. Verify the animation matches the real UI before release.
The illustrations cannot change settings, call tools or send messages.

The desktop plays the film locally once after an update. The terminal uses
the same script as keyboard-controlled illustrated cards. Both share one
dismissal record. New profiles see setup instead. Reduced motion and performance
mode use timed stills. Click or tap anywhere twice within 2.5 seconds to skip.
Space, Enter and Escape follow the same confirmation rule. Playback continues
while the hint is visible. The player follows the display refresh rate.

Replay from Settings → What's new. Click Replay tour on desktop or press `r` in the terminal. Check reduced motion, keyboard navigation and both light and dark terminal backgrounds.

## Preview a description

From the repository root, inspect the scene plan or export a 1080p video at 60 fps.
Use `--sound` for a quiet ambient track. Exports are silent by default.

```sh
cargo run --offline --locked --example tour < tours/preview.md
python3 scripts/tour.py --notes tours/preview.md --version Preview preview.mp4
python3 scripts/tour.py release.mp4
```

In an isolated debug profile set `TWYN_PREVIEW=1` and pass the description
as `TWYN_TOUR_NOTES` to try the desktop player. Previewing never dismisses the
real update. Release builds ignore both variables.

Export uses installed Python Playwright, Chromium and FFmpeg with libx264.
The browser receives only local assets. No export tools or MP4s are necessary
to watch an update inside Twyn. Run `cargo test --lib tour::` before tagging.
