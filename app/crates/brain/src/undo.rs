//! What was done and how to put it back. Memory only: the text a field held before never reaches the disk.

use crate::steps::{Kind, Step};
use deepdive_types::{Element, JobId, Undo};

#[derive(Clone, Debug)]
pub struct Entry {
    pub job: JobId,
    /// For example `typing into field "Name"`.
    pub what: String,
    pub app: String,
    /// `None`: this cannot be undone.
    pub undo: Option<Undo>,
    /// The step and control, so that undoing passes the same safety rules.
    pub step: Step,
    pub element: Option<Element>,
}

const MOST: usize = 50;
const MOST_TEXT: usize = 1 << 20;

/// Oldest first.
#[derive(Default)]
pub struct Journal {
    list: Vec<Entry>,
}

fn size(e: &Entry) -> usize {
    match &e.undo {
        Some(Undo::Text { before, after, .. }) => before.len() + after.len(),
        _ => 0,
    }
}

impl Journal {
    pub fn push(&mut self, mut e: Entry) {
        // The typed words are not needed again, and one copy fewer is kept.
        e.step.text = String::new();
        e.step.raw = String::new();
        self.list.push(e);
        while self.list.len() > MOST || self.list.len() > 1 && self.list.iter().map(size).sum::<usize>() > MOST_TEXT {
            self.list.remove(0);
        }
    }

    /// The next one to undo: the newest of `job` while it has any, else the newest of all.
    fn next(&self, job: Option<JobId>) -> Option<usize> {
        job.and_then(|j| self.list.iter().rposition(|e| e.job == j)).or_else(|| self.list.len().checked_sub(1))
    }

    pub fn newest(&self, job: Option<JobId>) -> Option<Entry> {
        self.next(job).map(|i| self.list[i].clone())
    }

    pub fn remove_newest(&mut self, job: Option<JobId>) {
        if let Some(i) = self.next(job) {
            self.list.remove(i);
        }
    }

    /// After an undo whose outcome is not known, trying again could do harm.
    pub fn give_up_newest(&mut self, job: Option<JobId>) {
        if let Some(i) = self.next(job) {
            self.list[i].undo = None;
        }
    }

    /// How many can be undone before one that cannot.
    pub fn count(&self) -> u32 {
        let mut left: Vec<&Entry> = self.list.iter().collect();
        let (mut n, mut job) = (0, None);
        while !left.is_empty() {
            let i = left.iter().rposition(|e| Some(e.job) == job).unwrap_or(left.len() - 1);
            if left[i].undo.is_none() {
                break;
            }
            job = Some(left[i].job);
            left.remove(i);
            n += 1;
        }
        n
    }
}

/// The step to show the safety rules before undoing: the control is used again, but nothing new is typed.
pub fn as_step(e: &Entry) -> Step {
    match &e.undo {
        Some(Undo::Text { .. } | Undo::Toggle { .. } | Undo::Select { .. }) => e.step.clone(),
        Some(Undo::Keys { keys, .. }) => Step { keys: keys.clone(), ..Step::new(Kind::Keys, "") },
        _ => Step::new(Kind::Undo, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(job: JobId, what: &str, can: bool) -> Entry {
        let undo = can.then_some(Undo::Activate { window: 1 });
        Entry { job, what: what.into(), app: String::new(), undo, step: Step::new(Kind::Press, what), element: None }
    }

    #[test]
    fn newest_first_within_a_job() {
        let mut j = Journal::default();
        for (job, what) in [(1, "a"), (2, "x"), (1, "b"), (2, "y")] {
            j.push(entry(job, what, true));
        }
        assert_eq!(j.count(), 4);
        let (mut job, mut order) = (None, vec![]);
        while let Some(e) = j.newest(job) {
            j.remove_newest(job);
            job = Some(e.job);
            order.push(e.what);
        }
        assert_eq!(order, ["y", "x", "b", "a"]);
    }

    #[test]
    fn counts_up_to_what_cannot_be_undone_and_stays_small() {
        let mut j = Journal::default();
        for (what, can) in [("a", true), ("send", false), ("b", true), ("c", true)] {
            j.push(entry(1, what, can));
        }
        assert_eq!(j.count(), 2);
        j.give_up_newest(None);
        assert_eq!(j.count(), 0);
        for _ in 0..200 {
            j.push(entry(2, "z", true));
        }
        assert_eq!(j.list.len(), MOST);
    }
}
