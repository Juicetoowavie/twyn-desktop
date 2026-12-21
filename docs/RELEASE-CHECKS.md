# Release checks

**Publishing requires a human decision.** A tag push does nothing. A maintainer
manually dispatches `Release` on the existing `v<workspace version>` tag.
The workflow rejects a branch, a mismatched version or missing changelog notes.
It can create a draft only. Never publish a partial draft left by an upload error.

## Evidence required by the workflow

`Release` calls the local `audit.yml` at the caller's revision. Each native job
checks its Rust host triple, formatting, UI tests, locked Rust tests and Clippy,
then builds release binaries. Linux ARM64 covers the terminal crate only.
The test jobs have read access, disable persisted checkout credentials and
receive no signing secrets. Desktop builds retain the project's platform
defaults (including ad hoc macOS signing) with updater signing deferred.

| Native host | Package evidence |
| --- | --- |
| Linux x86-64 | Check Debian version and architecture, extract the deb and AppImage, launch the deb payload and AppImage `AppRun` under Xvfb. |
| Linux ARM64 | Run the release terminal. No desktop package is supported. |
| Windows x64 | Test and extract NSIS with 7-Zip, check the embedded x64 PE executable and launch it without running setup. |
| macOS Apple silicon | Verify and mount the DMG read-only, check app identifier and ARM64 slice, launch the mounted executable and archive that app for updates. |

Every host runs the release terminal against a temporary profile. Checks include
the workspace version, help, invalid arguments, persistent Lockdown and an
actual `ask --model` round trip. An ephemeral loopback OpenAI-style fixture
checks the selected model and prompt and sends a random answer in two SSE
events. The CLI must print that answer. Discovery is restricted to the fixture.
This check provides no real-model inference or performance evidence.
Desktop checks use separate temporary profiles with Lockdown enabled, check
first launch and SQLite integrity, then migrate an older synthetic chat twice
and verify its draft, history, HUD default and Lockdown. These checks exercise
startup and persistence; interactive UI and installer behavior remain manual.

On Linux x86-64, `python3 scripts/test_ready_chat.py` also runs the desktop UI
in a private Xvfb session with a simulated ready model. It verifies keyboard
focus after switching windows, sending with Enter, multiline drafts during
streaming and recovery from an empty greeting. It requires Openbox, xdotool,
xmessage, dbus-run-session and the locked desktop build dependencies. It waits
for the Ready indicator and checks both click targets before typing. No model
server is used.

Only a manual release run on a version tag uploads checked files and `evidence.json` with platform,
SHA, version and SHA-256 digests. Keep the run URL, attempt number and all four
manifests with the release record; CI artifacts expire after seven days.
The draft job accepts only this run's current attempt and checks all nine
versioned files before signing. If retrying, rerun **all** jobs. Older green
branch runs and partial retries cannot supply missing evidence.

## Maintainer gates

1. Protect release tags and configure required reviewers and tag restrictions
   on the GitHub `release` environment. Store `TAURI_SIGNING_PRIVATE_KEY` and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` there. Environment approval rules are
   repository settings; workflow YAML alone cannot enforce reviewer setup.
   Before approval, review the tagged workflow, four manifests and native logs.
2. The approved job signs the checked desktop packages and `SHA256SUMS`,
   generates `latest.json` and stable aliases, rechecks the tag SHA and creates
   a draft. Independently verify signatures with the shipped public keys,
   validate the updater URLs and versions, and compare aliases to their
   versioned files. Check Windows publisher trust and macOS Developer ID,
   notarization and Gatekeeper separately. Updater signatures do not establish
   OS trust. If platform signing changes package bytes, rebuild and repeat
   validation before approval. Never replace checked assets in place.
3. On clean supported machines, record OS/architecture, asset digest, tester,
   date and results for install, first launch, restart, uninstall, and upgrade
   from the previous supported release. Include Windows terminal setup, NSIS,
   macOS app copying, Debian integration and AppImage execution. Verify the
   updater accepts valid packages, rejects tampering and preserves test data.
4. Separately record real model and hardware coverage: model and engine
   versions, CPU/GPU configuration, download, load, response, cancellation
   and offline behavior. Use disposable profiles and synthetic chats. Keep
   private diagnostics out of release evidence.
5. Hold publication for missing results, failed checks, changed bytes or a
   moved tag. A maintainer reviews the complete record and publishes manually.

## Offline regression checks

From the repository root, `python3 -B scripts/test_release_gate.py -v` uses
Python 3.11+ and PyYAML. It tests workflow structure, synthetic artifact
collection, failure cases, updater mapping, aliases and the loopback fixture.
It requires no credentials, installers, real profiles or models. Passing these
tests alone leaves native CI, signing and the manual checks outstanding.
