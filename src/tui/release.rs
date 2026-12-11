use std::io;
use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use tagwake::{ReleasePlan, ReleaseVersion, latest_version_tag};

use super::view::{Body, Flow, Frame, Span, Tone, hint, pad, primary, text};
use super::{input_character, terminal_lines, terminal_text};

pub(super) struct Release {
    baseline: io::Result<Option<Baseline>>,
    entry: Option<Entry>,
    selected_tag: Option<String>,
}

struct Baseline {
    tag: String,
    bumps: [String; 3],
}

#[derive(Default)]
struct Entry {
    input: String,
    invalid: bool,
}

pub(super) enum Action {
    Stay,
    Back,
    Review(ReleasePlan),
}

impl Release {
    pub(super) fn open(worktree_root: &Path, full_sha: &str) -> Self {
        let baseline = latest_version_tag(worktree_root, full_sha).map(|tag| {
            tag.map(|tag| {
                let bumps = ReleaseVersion::parse(&tag)
                    .expect("version lookup returns canonical tags")
                    .bump_tags();
                Baseline { tag, bumps }
            })
        });
        let entry = matches!(baseline, Ok(None)).then(Entry::default);
        Self {
            baseline,
            entry,
            selected_tag: None,
        }
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent, remote: &str) -> Action {
        let action_key = key.kind == KeyEventKind::Press && key.modifiers.is_empty();
        if let Some(tag) = &self.selected_tag {
            if action_key {
                match key.code {
                    KeyCode::Char('l') => {
                        return Action::Review(ReleasePlan::Local { tag: tag.clone() });
                    }
                    KeyCode::Char('p') => {
                        return Action::Review(ReleasePlan::Publish {
                            tag: tag.clone(),
                            remote: remote.to_owned(),
                        });
                    }
                    KeyCode::Backspace => self.selected_tag = None,
                    _ => {}
                }
            }
            return Action::Stay;
        }

        if let Some(entry) = &mut self.entry {
            match key.code {
                KeyCode::Left if action_key => {
                    if matches!(self.baseline, Ok(None)) {
                        return Action::Back;
                    }
                    self.entry = None;
                }
                KeyCode::Enter if action_key => {
                    if let Some(version) = ReleaseVersion::parse(&entry.input) {
                        self.selected_tag = Some(version.tag());
                    } else {
                        entry.invalid = true;
                    }
                }
                KeyCode::Backspace => {
                    entry.input.pop();
                    entry.invalid = false;
                }
                _ => {
                    if let Some(character) = input_character(key) {
                        entry.input.push(character);
                        entry.invalid = false;
                    }
                }
            }
        } else if action_key {
            match key.code {
                KeyCode::Backspace => return Action::Back,
                KeyCode::Char('e') if self.baseline.is_ok() => self.entry = Some(Entry::default()),
                KeyCode::Char(choice @ ('1' | '2' | '3')) => {
                    if let Ok(Some(baseline)) = &self.baseline {
                        let index = usize::from(choice as u8 - b'1');
                        self.selected_tag = Some(baseline.bumps[index].clone());
                    }
                }
                _ => {}
            }
        }
        Action::Stay
    }

    pub(super) fn screen(
        &self,
        remote: &str,
        badge: Span,
        full_sha: &str,
        width: u16,
    ) -> (Frame, Body) {
        let mut body = Body::new(width);
        body.heading("Commit");
        body.field("Pinned commit", &terminal_text(full_sha), Tone::Strong);

        if let Some(tag) = &self.selected_tag {
            let remote = terminal_text(remote);
            body.heading("Release");
            body.field("Release tag", &terminal_text(tag), Tone::Strong);
            body.heading("Publishing");
            body.row(vec![
                pad(2),
                text("l", Tone::Strong),
                pad(2),
                text("Keep local", Tone::Plain),
            ]);
            body.lead(
                vec![
                    pad(2),
                    text("p", Tone::Strong),
                    pad(2),
                    text("Publish to ", Tone::Plain),
                ],
                &remote,
                Tone::Strong,
                5,
            );
            body.gap();
            body.paragraph(
                2,
                "The tag is created only after the deployment is verified.",
                Tone::Muted,
                Flow::Words,
            );
            let hints = vec![
                hint("l", "Keep local"),
                hint("p", "Publish"),
                hint("Backspace", "Back"),
                hint("Esc", "Cancel"),
            ];
            return (Frame::new("Tag publishing", Some(badge), hints), body);
        }

        body.heading("Version");
        let baseline = match &self.baseline {
            Ok(baseline) => baseline,
            Err(error) => {
                body.note("✗", "Version tags are unavailable", Tone::Danger);
                body.lines(&terminal_lines(&error.to_string()), Tone::Plain);
                let hints = vec![hint("Backspace", "Back"), hint("Esc", "Cancel")];
                return (Frame::new("Tagged release", Some(badge), hints), body);
            }
        };

        match baseline {
            Some(baseline) => {
                body.field("Reachable baseline", &baseline.tag, Tone::Strong);
            }
            None => body.field("Reachable baseline", "none", Tone::Plain),
        }
        let hints = match (&self.entry, baseline) {
            (Some(entry), _) => {
                body.field(
                    "Version",
                    &format!("{}▏", terminal_text(&entry.input)),
                    Tone::Strong,
                );
                if entry.invalid {
                    body.note(
                        "✗",
                        "Invalid version. Use MAJOR.MINOR.PATCH with an optional v.",
                        Tone::Danger,
                    );
                    body.paragraph(
                        4,
                        "Use digits without leading zeros.",
                        Tone::Plain,
                        Flow::Words,
                    );
                } else if let Some(version) = ReleaseVersion::parse(&entry.input) {
                    body.field("Release tag", &version.tag(), Tone::Strong);
                } else {
                    body.paragraph(
                        2,
                        "Enter MAJOR.MINOR.PATCH (optional leading v)",
                        Tone::Muted,
                        Flow::Words,
                    );
                }
                vec![
                    primary("Enter", "Continue"),
                    hint("Backspace", "Delete"),
                    hint("←", "Back"),
                    hint("Esc", "Cancel"),
                ]
            }
            (None, Some(baseline)) => {
                body.gap();
                for (key, (bump, tag)) in ["1", "2", "3"]
                    .into_iter()
                    .zip(["Major", "Minor", "Patch"].into_iter().zip(&baseline.bumps))
                {
                    body.row(vec![
                        pad(2),
                        text(key, Tone::Strong),
                        pad(2),
                        text(format!("{bump:<7}"), Tone::Plain),
                        text(tag.as_str(), Tone::Strong),
                    ]);
                }
                vec![
                    primary("1/2/3", "Choose bump"),
                    hint("e", "Enter version"),
                    hint("Backspace", "Back"),
                    hint("Esc", "Cancel"),
                ]
            }
            (None, None) => unreachable!("a missing baseline opens explicit entry"),
        };
        (Frame::new("Tagged release", Some(badge), hints), body)
    }
}
