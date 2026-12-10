use std::io;
use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use tagwake::{latest_version_tag, ReleasePlan, ReleaseVersion};

use super::{input_character, terminal_text};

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

    pub(super) fn render(&self, remote: &str) -> String {
        if let Some(tag) = &self.selected_tag {
            let remote = terminal_text(remote);
            return format!(
                "Tag publishing\r\n\r\nRelease tag: {tag}\r\n\r\n\
                 l Keep local\r\np Publish to {remote}\r\n\r\nBackspace Back   Esc Cancel"
            );
        }

        let baseline = match &self.baseline {
            Ok(baseline) => baseline,
            Err(error) => {
                let details = error
                    .to_string()
                    .lines()
                    .map(terminal_text)
                    .collect::<Vec<_>>()
                    .join("\r\n");
                return format!(
                    "Tagged release\r\n\r\n{details}\r\n\r\nBackspace Back   Esc Cancel"
                );
            }
        };

        let baseline_line = match baseline {
            Some(baseline) => format!("Reachable baseline: {}", baseline.tag),
            None => "Reachable baseline: none".to_owned(),
        };
        let details = match (&self.entry, baseline) {
            (Some(entry), _) => {
                let input = terminal_text(&entry.input);
                let feedback = if entry.invalid {
                    "Invalid version. Use MAJOR.MINOR.PATCH with an optional v.\r\n\
                     Use digits without leading zeros."
                        .to_owned()
                } else if let Some(version) = ReleaseVersion::parse(&entry.input) {
                    format!("Release tag: {}", version.tag())
                } else {
                    "Enter MAJOR.MINOR.PATCH (optional leading v)".to_owned()
                };
                format!(
                    "Version: {input}▏\r\n{feedback}\r\n\r\nEnter Continue   ← Back   Esc Cancel"
                )
            }
            (None, Some(baseline)) => {
                let [major, minor, patch] = &baseline.bumps;
                format!(
                    "1 Major   {major}\r\n2 Minor   {minor}\r\n3 Patch   {patch}\r\n\r\n\
                     e Enter version   Backspace Back   Esc Cancel"
                )
            }
            (None, None) => unreachable!("a missing baseline opens explicit entry"),
        };
        format!("Tagged release\r\n\r\n{baseline_line}\r\n\r\n{details}")
    }
}
