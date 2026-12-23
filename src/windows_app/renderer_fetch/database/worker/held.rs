//! Holds a document's database work back while its renderer has no room for a reply.
//!
//! One thread serves every tab, so it can neither wait for a busy renderer nor drop a reply that a
//! Promise needs. Work of one document keeps its order; other documents go on.

use super::*;

type Document = (TabId, DocumentId);

pub(super) enum Kind {
    /// Needs room for a reply.
    Request(Document),
    /// Follows the document's earlier requests.
    Control(Document),
    /// The document, or every document of the tab, is going away: its requests still run, so that
    /// writes a page made last are kept.
    Leave(TabId, Option<DocumentId>),
}

/// Performs all of `held` that can run now, telling `perform` when nobody waits for the reply.
pub(super) fn release<W>(
    held: &mut VecDeque<W>,
    kind: impl Fn(&W) -> Kind,
    has_room: impl Fn(&W) -> bool,
    mut perform: impl FnMut(W, bool),
) {
    let mut waiting: HashSet<Document> = HashSet::new();
    let mut kept: VecDeque<(Document, W)> = VecDeque::new();
    for work in std::mem::take(held) {
        match kind(&work) {
            Kind::Request(document) if waiting.contains(&document) || !has_room(&work) => {
                waiting.insert(document);
                kept.push_back((document, work));
            }
            Kind::Control(document) if waiting.contains(&document) => {
                kept.push_back((document, work));
            }
            Kind::Request(_) | Kind::Control(_) => perform(work, false),
            Kind::Leave(tab, document) => {
                let leaves = |owner: &Document| {
                    owner.0 == tab && document.is_none_or(|document| owner.1 == document)
                };
                let (leaving, staying): (VecDeque<_>, VecDeque<_>) =
                    kept.into_iter().partition(|(owner, _)| leaves(owner));
                leaving
                    .into_iter()
                    .for_each(|(_, work)| perform(work, true));
                kept = staying;
                waiting.retain(|owner| !leaves(owner));
                perform(work, false);
            }
        }
    }
    held.extend(kept.into_iter().map(|(_, work)| work));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Releases requests `(document, number)`, controls (negative numbers) and leaves (zero) with
    /// room for `room` replies, and returns what ran and what is still held.
    fn run(work: &[(u64, i32)], room: usize) -> (Vec<(i32, bool)>, Vec<i32>) {
        let mut held = work.iter().copied().collect::<VecDeque<_>>();
        let (room, mut ran) = (Cell::new(room), Vec::new());
        let tab = TabId::first();
        release(
            &mut held,
            |&(document, number)| {
                let document = DocumentId::new(document).unwrap();
                match number {
                    0 => Kind::Leave(tab, Some(document)),
                    1.. => Kind::Request((tab, document)),
                    _ => Kind::Control((tab, document)),
                }
            },
            // Document 1's renderer is busy; document 2's always has room.
            |&(document, _)| document == 2 || room.get() > 0,
            |(document, number), leaving| {
                if document == 1 && number > 0 && !leaving {
                    room.set(room.get() - 1);
                }
                ran.push((number, leaving));
            },
        );
        (ran, held.into_iter().map(|(_, number)| number).collect())
    }

    #[test]
    fn a_busy_renderer_holds_only_its_own_work_and_keeps_its_order() {
        let (ran, held) = run(&[(1, 1), (1, 2), (2, 10), (1, -1), (1, 3), (2, -2)], 1);
        assert_eq!(ran, [(1, false), (10, false), (-2, false)]);
        assert_eq!(held, [2, -1, 3]);
    }

    #[test]
    fn a_leaving_document_still_performs_what_it_asked_for() {
        let (ran, held) = run(&[(1, 1), (1, 2), (2, 10), (1, 0)], 0);
        assert_eq!(ran, [(10, false), (1, true), (2, true), (0, false)]);
        assert!(held.is_empty());
    }
}
