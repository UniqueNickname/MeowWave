use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::Error;

const MAX_ORIGIN: usize = 80;
const MAX_TITLE: usize = 300;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RowFlag {
    Ready,
    Duplicate,
    Error,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub(crate) enum Origin {
    #[default]
    Batch,
    Local,
    Custom {
        value: String,
    },
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Choice {
    recording_id: Uuid,
    // A display label only. Publication must revalidate the canonical ID.
    title: String,
}

#[derive(Clone, Default, Serialize)]
struct Decision {
    origin: Origin,
    excluded: bool,
    choice: Option<Choice>,
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct Draft {
    revision: u32,
    origin: Option<String>,
    decisions: BTreeMap<usize, Decision>,
    confirmed: Option<Vec<ConfirmedRow>>,
}

#[derive(Clone, Serialize)]
pub(super) struct ConfirmedRow {
    pub(super) index: usize,
    pub(super) recording_id: Uuid,
    // None is the local file label. A supplied label is never a provider ID.
    pub(super) declared_origin: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct IndexedChoice {
    index: usize,
    choice: Choice,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub(crate) enum Edit {
    BatchOrigin { value: String },
    RowOrigin { index: usize, origin: Origin },
    Choose { index: usize, choice: Choice },
    Exclude { indices: Vec<usize>, excluded: bool },
    Accept { choices: Vec<IndexedChoice> },
    Confirm,
    Reopen,
}

fn single_line(input: &str, limit: usize) -> Result<&str, Error> {
    if input.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        return Err(Error::Invalid);
    }
    let value = input.trim();
    if value.chars().count() > limit {
        return Err(Error::Invalid);
    }
    Ok(value)
}

pub(super) fn declared_origin(value: &str) -> Result<Option<String>, Error> {
    let value = single_line(value, MAX_ORIGIN)?;
    Ok((!value.is_empty()).then(|| value.to_owned()))
}

fn validated(mut choice: Choice) -> Result<Choice, Error> {
    let title = single_line(&choice.title, MAX_TITLE)?;
    if title.is_empty() || choice.recording_id.is_nil() {
        return Err(Error::Invalid);
    }
    choice.title = title.to_owned();
    Ok(choice)
}

impl Draft {
    pub(super) fn frozen(&self, revision: u32) -> Result<Vec<ConfirmedRow>, Error> {
        if self.revision != revision {
            return Err(Error::Conflict);
        }
        self.confirmed.clone().ok_or(Error::Invalid)
    }

    fn choose(&mut self, index: usize, choice: Choice) {
        let entry = self.decisions.entry(index).or_default();
        entry.choice = Some(choice);
        entry.excluded = false;
    }

    pub(super) fn apply(
        &mut self,
        rows: &[RowFlag],
        revision: u32,
        edit: Edit,
    ) -> Result<(), Error> {
        if revision != self.revision || (self.confirmed.is_some() && !matches!(edit, Edit::Reopen))
        {
            return Err(Error::Conflict);
        }
        let valid = |index: usize| rows.get(index).is_some();
        match edit {
            Edit::BatchOrigin { value } => {
                let value = single_line(&value, MAX_ORIGIN)?;
                self.origin = (!value.is_empty()).then(|| value.to_owned());
            }
            Edit::RowOrigin { index, mut origin } if valid(index) => {
                if let Origin::Custom { value } = &mut origin {
                    let text = single_line(value, MAX_ORIGIN)?;
                    if text.is_empty() {
                        return Err(Error::Invalid);
                    }
                    *value = text.to_owned();
                }
                self.decisions.entry(index).or_default().origin = origin;
            }
            Edit::Choose { index, choice } if rows.get(index) == Some(&RowFlag::Ready) => {
                self.choose(index, validated(choice)?);
            }
            Edit::Accept { choices } if !choices.is_empty() && choices.len() <= rows.len() => {
                let mut checked = BTreeMap::new();
                for IndexedChoice { index, choice } in choices {
                    if rows.get(index) != Some(&RowFlag::Ready)
                        || self
                            .decisions
                            .get(&index)
                            .is_some_and(|row| row.excluded || row.choice.is_some())
                        || checked.insert(index, validated(choice)?).is_some()
                    {
                        return Err(Error::Invalid);
                    }
                }
                for (index, choice) in checked {
                    self.choose(index, choice);
                }
            }
            Edit::Exclude { indices, excluded }
                if !indices.is_empty()
                    && indices.len() <= rows.len()
                    && indices.iter().copied().all(valid) =>
            {
                for index in indices {
                    self.decisions.entry(index).or_default().excluded = excluded;
                }
            }
            Edit::Confirm => {
                let mut seen = BTreeSet::new();
                let mut confirmed = Vec::new();
                for (&index, entry) in &self.decisions {
                    let Some(choice) = entry.choice.as_ref().filter(|_| !entry.excluded) else {
                        continue;
                    };
                    if rows.get(index) != Some(&RowFlag::Ready) || !seen.insert(choice.recording_id)
                    {
                        return Err(Error::Invalid);
                    }
                    let declared_origin = match &entry.origin {
                        Origin::Local => None,
                        Origin::Batch => self.origin.clone(),
                        Origin::Custom { value } => Some(value.clone()),
                    };
                    confirmed.push(ConfirmedRow {
                        index,
                        recording_id: choice.recording_id,
                        declared_origin,
                    });
                }
                if confirmed.is_empty() {
                    return Err(Error::Invalid);
                }
                self.confirmed = Some(confirmed);
            }
            Edit::Reopen => self.confirmed = None,
            _ => return Err(Error::Invalid),
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_and_exclusions_are_frozen_at_confirmation() {
        let mut draft = Draft::default();
        let rows = vec![RowFlag::Ready; 100];
        let revise = |draft: &mut Draft, edit| draft.apply(&rows, draft.revision, edit).unwrap();
        for index in [0, 35, 50, 99] {
            revise(
                &mut draft,
                Edit::Choose {
                    index,
                    choice: Choice {
                        recording_id: Uuid::new_v4(),
                        title: "Song".into(),
                    },
                },
            );
        }
        revise(
            &mut draft,
            Edit::BatchOrigin {
                value: "  Monochrome ".into(),
            },
        );
        revise(
            &mut draft,
            Edit::RowOrigin {
                index: 35,
                origin: Origin::Local,
            },
        );
        revise(
            &mut draft,
            Edit::RowOrigin {
                index: 50,
                origin: Origin::Custom {
                    value: " Nyaa.si ".into(),
                },
            },
        );
        revise(
            &mut draft,
            Edit::Exclude {
                indices: vec![99],
                excluded: true,
            },
        );
        revise(&mut draft, Edit::Confirm);
        let confirmed = draft.confirmed.as_ref().unwrap();
        assert_eq!(
            confirmed
                .iter()
                .map(|row| (row.index, row.declared_origin.as_deref()))
                .collect::<Vec<_>>(),
            vec![(0, Some("Monochrome")), (35, None), (50, Some("Nyaa.si"))]
        );
        assert_eq!(
            draft.apply(&rows, draft.revision, Edit::Confirm),
            Err(Error::Conflict)
        );
        revise(&mut draft, Edit::Reopen);
        revise(
            &mut draft,
            Edit::BatchOrigin {
                value: String::new(),
            },
        );
        revise(
            &mut draft,
            Edit::RowOrigin {
                index: 50,
                origin: Origin::Batch,
            },
        );
        revise(&mut draft, Edit::Confirm);
        assert!(draft
            .confirmed
            .unwrap()
            .iter()
            .all(|row| row.declared_origin.is_none()));
    }

    #[test]
    fn exact_group_is_atomic_and_repeated_bindings_cannot_be_confirmed() {
        let mut draft = Draft::default();
        let rows = [RowFlag::Ready, RowFlag::Ready, RowFlag::Error];
        let id = Uuid::new_v4();
        let entry = |index| IndexedChoice {
            index,
            choice: Choice {
                recording_id: id,
                title: format!("Track {index}"),
            },
        };
        assert_eq!(
            draft.apply(
                &rows,
                0,
                Edit::Accept {
                    choices: vec![entry(0), entry(2)]
                }
            ),
            Err(Error::Invalid)
        );
        assert!(draft.decisions.is_empty());
        assert!(draft
            .apply(
                &rows,
                0,
                Edit::Accept {
                    choices: vec![entry(0), entry(1)]
                }
            )
            .is_ok());
        assert_eq!(draft.apply(&rows, 1, Edit::Confirm), Err(Error::Invalid));
        assert_eq!(draft.revision, 1);
        assert!(draft.confirmed.is_none());
        assert!(draft
            .apply(
                &rows,
                1,
                Edit::Exclude {
                    indices: vec![1],
                    excluded: true
                }
            )
            .is_ok());
        assert!(draft.apply(&rows, 2, Edit::Confirm).is_ok());
        assert_eq!(draft.confirmed.unwrap()[0].recording_id, id);
    }

    #[test]
    fn native_rejects_stale_bad_indices_and_invalid_origin_without_partial_change() {
        let mut draft = Draft::default();
        let rows = [RowFlag::Ready, RowFlag::Duplicate, RowFlag::Error];
        assert_eq!(draft.apply(&rows, 1, Edit::Confirm), Err(Error::Conflict));
        assert_eq!(
            draft.apply(
                &rows,
                0,
                Edit::Exclude {
                    indices: vec![0, 3],
                    excluded: true
                }
            ),
            Err(Error::Invalid)
        );
        for value in [
            "\nMonochrome".to_owned(),
            "a\u{2028}b".to_owned(),
            "界".repeat(81),
        ] {
            assert_eq!(
                draft.apply(&rows, 0, Edit::BatchOrigin { value }),
                Err(Error::Invalid)
            );
        }
        for index in [1, 2, 3] {
            assert_eq!(
                draft.apply(
                    &rows,
                    0,
                    Edit::Choose {
                        index,
                        choice: Choice {
                            recording_id: Uuid::new_v4(),
                            title: "Song".into()
                        }
                    }
                ),
                Err(Error::Invalid)
            );
        }
        assert!(draft.decisions.is_empty());
        assert_eq!(draft.revision, 0);
        assert!(single_line(&"🎵".repeat(80), MAX_ORIGIN).is_ok());
    }
}
