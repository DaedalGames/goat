//! Which pages may enter the text and vector indexes.
//!
//! A page edited outside GOAT can hold a secret or text the person asked to forget. The person's
//! file stays as it is and exact search still reads it; the derived indexes never copy it.

use std::collections::{HashMap, HashSet};

use crate::forget::{ForgetTombstone, check_anti_resurrection};
use crate::io::{normalize_lf, sha256_hex};
use crate::search::SearchableDoc;
use crate::secrets::scan_for_secrets;

/// Whether `content` at `path` may be indexed, by the same rules as a write through GOAT.
pub(crate) fn may_index(tombstones: &[ForgetTombstone], path: &str, content: &str) -> bool {
    let text = normalize_lf(content);
    scan_for_secrets(&text).is_ok()
        && check_anti_resurrection(tombstones, Some(path), None, None, &text).is_none()
}

struct Verdict {
    revision: String,
    allowed: bool,
}

/// Remembers the verdict per page, so a refresh checks only pages that changed, and only newly
/// forgotten items on the others. Holds one entry per page of the last pass.
#[derive(Default)]
pub(crate) struct IndexGuard {
    selectors: HashSet<String>,
    pages: HashMap<String, Verdict>,
    #[cfg(test)]
    full_checks: usize,
}

impl IndexGuard {
    pub(crate) fn retain_indexable(
        &mut self,
        tombstones: &[ForgetTombstone],
        docs: &mut Vec<SearchableDoc>,
    ) {
        let selectors: Vec<String> = tombstones.iter().map(selector_key).collect();
        let current: HashSet<String> = selectors.iter().cloned().collect();
        if !self.selectors.is_subset(&current) {
            // Something is no longer forgotten, so a refused page may be allowed again.
            self.pages.clear();
        }
        let added: Vec<ForgetTombstone> = tombstones
            .iter()
            .zip(&selectors)
            .filter(|(_, key)| !self.selectors.contains(*key))
            .map(|(tombstone, _)| tombstone.clone())
            .collect();
        let mut pages = HashMap::with_capacity(docs.len());
        docs.retain(|doc| {
            let known = self
                .pages
                .remove(&doc.path)
                .filter(|v| v.revision == doc.revision);
            let allowed = match known {
                Some(v) if !v.allowed || added.is_empty() => v.allowed,
                Some(_) => {
                    let text = normalize_lf(&doc.content);
                    check_anti_resurrection(&added, Some(&doc.path), None, None, &text).is_none()
                }
                None => {
                    #[cfg(test)]
                    {
                        self.full_checks += 1;
                    }
                    may_index(tombstones, &doc.path, &doc.content)
                }
            };
            pages.insert(
                doc.path.clone(),
                Verdict {
                    revision: doc.revision.clone(),
                    allowed,
                },
            );
            allowed
        });
        self.pages = pages;
        self.selectors = current;
    }
}

/// Identifies what a tombstone matches. Leaves out the devices that confirmed it, which change often.
fn selector_key(ts: &ForgetTombstone) -> String {
    sha256_hex(
        format!(
            "{:?}",
            (
                &ts.memory_id,
                &ts.sentence,
                &ts.source_id,
                &ts.path,
                &ts.page_id,
                &ts.salt,
                &ts.shingle_hashes,
                &ts.content_sha256,
            )
        )
        .as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use goat2_contracts::{MemoryFileKind, MemoryForgetTarget};

    use super::*;

    fn docs(texts: &[&str]) -> Vec<SearchableDoc> {
        texts
            .iter()
            .enumerate()
            .map(|(i, text)| SearchableDoc {
                path: format!("projects/p{i}.md"),
                kind: MemoryFileKind::Project,
                revision: crate::io::revision_for(text.as_bytes()),
                updated_at: String::new(),
                content: (*text).to_owned(),
            })
            .collect()
    }

    fn forgotten(id: &str, sentence: &str) -> ForgetTombstone {
        ForgetTombstone::from_target(
            &MemoryForgetTarget {
                tombstone_id: id.to_owned(),
                memory_id: None,
                sentence: Some(sentence.to_owned()),
                source_id: None,
                path: None,
            },
            "2026-12-20T10:00:00Z".to_owned(),
            "tester".to_owned(),
        )
    }

    fn pass(guard: &mut IndexGuard, list: &[ForgetTombstone], texts: &[&str]) -> usize {
        let mut docs = docs(texts);
        guard.retain_indexable(list, &mut docs);
        docs.len()
    }

    #[test]
    fn an_unchanged_page_is_checked_once_until_something_is_no_longer_forgotten() {
        let mut guard = IndexGuard::default();
        let mut list = vec![forgotten("a", "red kites over the old harbour")];
        let texts = ["one plain page", "blue boats under the new bridge", "three"];
        assert_eq!(pass(&mut guard, &list, &texts), 3);
        assert_eq!(pass(&mut guard, &list, &texts), 3);
        assert_eq!(guard.full_checks, 3);

        // A peer confirming the forget changes nothing about what is forgotten.
        list[0].purged_devices.insert("dev-b".to_owned());
        assert_eq!(pass(&mut guard, &list, &texts), 3);
        assert_eq!(guard.full_checks, 3);

        // One changed page is checked again; a new forgotten sentence still reaches the others.
        assert_eq!(pass(&mut guard, &list, &["edited", texts[1], texts[2]]), 3);
        assert_eq!(guard.full_checks, 4);
        list.push(forgotten("b", "blue boats under the new bridge"));
        assert_eq!(pass(&mut guard, &list, &["edited", texts[1], texts[2]]), 2);
        assert_eq!(guard.full_checks, 4);

        list.pop();
        assert_eq!(pass(&mut guard, &list, &["edited", texts[1], texts[2]]), 3);
        assert_eq!(guard.full_checks, 7);

        // Pages that are gone are not remembered.
        assert_eq!(pass(&mut guard, &list, &["edited"]), 1);
        assert_eq!(guard.pages.len(), 1);
    }
}
