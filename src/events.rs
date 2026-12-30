use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::ValueEnum;
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use notify::EventKind;
use notify::event::{ModifyKind, RenameMode};
use serde::Serialize;

use crate::watch::{Observation, Root};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Create,
    Modify,
    Remove,
    Rename,
    Other,
}

impl Kind {
    pub fn from_event(kind: EventKind) -> Option<Self> {
        Some(match kind {
            EventKind::Create(_) => Self::Create,
            EventKind::Modify(ModifyKind::Name(_)) => Self::Rename,
            EventKind::Modify(_) => Self::Modify,
            EventKind::Remove(_) => Self::Remove,
            EventKind::Any | EventKind::Other => Self::Other,
            EventKind::Access(_) => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Modify => "modify",
            Self::Remove => "remove",
            Self::Rename => "rename",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RenameSide {
    From,
    To,
}

impl RenameSide {
    pub fn label(self) -> &'static str {
        match self {
            Self::From => "from",
            Self::To => "to",
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Change {
    pub kind: Kind,
    pub paths: Vec<PathBuf>,
    pub rename_side: Option<RenameSide>,
}

pub struct Filter<'a> {
    roots: &'a [Root],
    recursive: bool,
    kinds: &'a [Kind],
    include: GlobSet,
    exclude: GlobSet,
}

impl<'a> Filter<'a> {
    pub fn new(
        roots: &'a [Root],
        recursive: bool,
        kinds: &'a [Kind],
        include: &[String],
        exclude: &[String],
    ) -> Result<Self> {
        Ok(Self {
            roots,
            recursive,
            kinds,
            include: compile_globs("--include", include)?,
            exclude: compile_globs("--exclude", exclude)?,
        })
    }

    fn match_path(&self, path: &Path) -> PathMatch {
        let mut matched = PathMatch::Hidden;
        for relative in self
            .roots
            .iter()
            .filter_map(|root| root.relative(path, self.recursive))
        {
            if self.exclude.is_match(relative) {
                return PathMatch::Hidden;
            }
            if self.include.is_empty() || self.include.is_match(relative) {
                matched = PathMatch::Included;
            } else if matched == PathMatch::Hidden {
                matched = PathMatch::Visible;
            }
        }
        matched
    }

    pub fn apply(
        &self,
        observation: Observation,
        debounce: &mut Debounce,
        window: Duration,
    ) -> Option<Change> {
        let observed = observation.instant;
        let event = observation.event;
        let kind = Kind::from_event(event.kind)?;
        let requested = self.kinds.is_empty() || self.kinds.contains(&kind);
        if !requested && (window.is_zero() || !matches!(kind, Kind::Create | Kind::Remove)) {
            return None;
        }

        let mut rename_side = match event.kind {
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => Some(RenameSide::From),
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => Some(RenameSide::To),
            _ => None,
        };
        let paired = event.kind == EventKind::Modify(ModifyKind::Name(RenameMode::Both))
            && event.paths.len() == 2;
        let mut included = false;
        let mut paths = Vec::new();
        for (index, path) in event.paths.into_iter().enumerate() {
            match self.match_path(&path) {
                PathMatch::Hidden if paired => {
                    rename_side = Some(if index == 0 {
                        RenameSide::To
                    } else {
                        RenameSide::From
                    });
                }
                PathMatch::Hidden => {}
                PathMatch::Visible => paths.push(path),
                PathMatch::Included => {
                    paths.push(path);
                    included = true;
                }
            }
        }
        let change = included.then_some(Change {
            kind,
            paths,
            rename_side,
        })?;
        // A hidden remove still ends the lifetime of a file in a create-only stream.
        // Never let filtered events occupy slots in the bounded debounce cache.
        if requested {
            debounce.allows(&change, observed, window).then_some(change)
        } else {
            debounce.reset_lifetime(&change);
            None
        }
    }
}

#[derive(PartialEq)]
enum PathMatch {
    Hidden,
    Visible,
    Included,
}

fn compile_globs(option: &str, patterns: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = GlobBuilder::new(pattern)
            .literal_separator(true)
            .backslash_escape(true)
            .build()
            .with_context(|| format!("invalid {option} glob {pattern:?}"))?;
        set.add(glob);
    }
    set.build()
        .with_context(|| format!("unable to compile {option} globs"))
}

const RENAME_WAIT: Duration = Duration::from_millis(25);
const MAX_RECENT_EVENTS: usize = 8_192;

#[derive(Default)]
pub struct RenameBuffer(VecDeque<Observation>);

impl RenameBuffer {
    pub fn push(&mut self, observation: Observation) {
        let event = &observation.event;
        if event.kind == EventKind::Modify(ModifyKind::Name(RenameMode::Both))
            && let Some(tracker) = event.tracker()
            && let [from, to] = &event.paths[..]
        {
            // Inotify can send From, To and then Both with the same cookie.
            // Remove only the two matching halves, leaving unknown endpoints alone.
            self.0.retain(|pending| {
                let part = &pending.event;
                if part.tracker() != Some(tracker) {
                    return true;
                }
                match part.kind {
                    EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                        part.paths.as_slice() != [from.as_path()]
                    }
                    EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                        part.paths.as_slice() != [to.as_path()]
                    }
                    _ => true,
                }
            });
        }
        self.0.push_back(observation);
    }

    pub fn wait(&self) -> Option<Duration> {
        let front = self.0.front()?;
        let event = &front.event;
        let waiting_for_pair = self.0.len() < MAX_RECENT_EVENTS
            && event.tracker().is_some()
            && matches!(
                event.kind,
                EventKind::Modify(ModifyKind::Name(RenameMode::From | RenameMode::To))
            );
        Some(if waiting_for_pair {
            RENAME_WAIT.saturating_sub(front.instant.elapsed())
        } else {
            Duration::ZERO
        })
    }

    pub fn pop(&mut self) -> Option<Observation> {
        self.0.pop_front()
    }
}

#[derive(Default)]
pub struct Debounce {
    recent: HashMap<Change, Instant>,
    order: VecDeque<(Instant, Change)>,
}

impl Debounce {
    fn reset_lifetime(&mut self, change: &Change) {
        let opposite = match change.kind {
            Kind::Create => Kind::Remove,
            Kind::Remove => Kind::Create,
            _ => return,
        };
        let mut previous = change.clone();
        previous.kind = opposite;
        self.recent.remove(&previous);
        if change.kind == Kind::Remove {
            previous.kind = Kind::Modify;
            self.recent.remove(&previous);
        }
    }

    fn allows(&mut self, change: &Change, now: Instant, window: Duration) -> bool {
        if window.is_zero() {
            return true;
        }

        while let Some((then, previous)) = self.order.front() {
            if now.duration_since(*then) < window && self.order.len() < MAX_RECENT_EVENTS {
                break;
            }
            if self.recent.get(previous) == Some(then) {
                self.recent.remove(previous);
            }
            self.order.pop_front();
        }
        if self.recent.contains_key(change) {
            return false;
        }
        self.reset_lifetime(change);
        self.recent.insert(change.clone(), now);
        self.order.push_back((now, change.clone()));
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use notify::Event;

    use super::*;

    #[test]
    fn recreation_resets_the_window_and_old_expirations_preserve_new_entries() {
        let mut debounce = Debounce::default();
        let created = Change {
            kind: Kind::Create,
            paths: vec![PathBuf::from("a")],
            rename_side: None,
        };
        let removed = Change {
            kind: Kind::Remove,
            ..created.clone()
        };
        let start = Instant::now();
        let window = Duration::from_millis(100);
        assert!(debounce.allows(&created, start, window));
        assert!(debounce.allows(&removed, start, window));
        assert!(debounce.allows(&created, start + Duration::from_millis(20), window));
        assert!(!debounce.allows(&created, start + window, window));
        assert!(debounce.allows(&removed, start + window, window));
    }

    #[test]
    fn filtered_events_reset_debounce_when_a_file_is_recreated() {
        use notify::event::{CreateKind, RemoveKind};
        let temp = tempfile::tempdir().unwrap();
        let roots = [Root::resolve(temp.path()).unwrap()];
        let path = temp.path().canonicalize().unwrap().join("file");
        let create = EventKind::Create(CreateKind::File);
        let remove = EventKind::Remove(RemoveKind::File);
        let modify = EventKind::Modify(ModifyKind::Any);
        for (kind, first, intervening) in [
            (Kind::Create, create, remove),
            (Kind::Remove, remove, create),
            (Kind::Modify, modify, remove),
        ] {
            let kinds = [kind];
            let filter = Filter::new(&roots, true, &kinds, &[], &[]).unwrap();
            let mut debounce = Debounce::default();
            let mut send = |kind| {
                let observation = Observation {
                    event: Event::new(kind).add_path(path.clone()),
                    instant: Instant::now(),
                    time: SystemTime::now(),
                };
                filter
                    .apply(observation, &mut debounce, Duration::from_secs(60))
                    .is_some()
            };
            assert!(send(first));
            assert!(!send(first));
            assert!(!send(intervening));
            assert!(send(first));
            assert!(!send(first));
        }
    }

    #[test]
    fn debounce_uses_a_fixed_window_for_each_change() {
        let mut debounce = Debounce::default();
        let modify = Change {
            kind: Kind::Modify,
            paths: vec![PathBuf::from("a")],
            rename_side: None,
        };
        let remove = Change {
            kind: Kind::Remove,
            ..modify.clone()
        };
        let start = Instant::now();
        let window = Duration::from_millis(100);
        assert!(debounce.allows(&modify, start, window));
        assert!(!debounce.allows(&modify, start + Duration::from_millis(90), window));
        assert!(debounce.allows(&remove, start + Duration::from_millis(90), window));
        assert!(debounce.allows(&modify, start + window, window));
    }

    #[test]
    fn tracked_rename_pair_replaces_only_its_matching_half_events() {
        let from = PathBuf::from("from");
        let to = PathBuf::from("to");
        let other = PathBuf::from("unmatched");
        let instant = Instant::now();
        let time = SystemTime::now();
        let mut rename = RenameBuffer::default();
        for (mode, paths) in [
            (RenameMode::From, vec![other.clone()]),
            (RenameMode::From, vec![from.clone()]),
            (RenameMode::To, vec![to.clone()]),
            (RenameMode::Both, vec![from.clone(), to.clone()]),
        ] {
            let mut event = Event::new(EventKind::Modify(ModifyKind::Name(mode))).set_tracker(4);
            event.paths = paths;
            rename.push(Observation {
                event,
                instant,
                time,
            });
        }
        assert_eq!(rename.pop().unwrap().event.paths, vec![other]);
        assert_eq!(rename.pop().unwrap().event.paths, vec![from, to]);
        assert!(rename.pop().is_none());
    }
}
