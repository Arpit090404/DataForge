use std::collections::BTreeMap;

const MAX_EVIDENCE: usize = 8;
const MAX_ID_BYTES: usize = 128;
const MAX_EVIDENCE_BYTES: usize = 24 * 1024;
const MAX_GRANT_SECONDS: u64 = 8 * 60 * 60;

/// Reviewed synthetic scope supplied by the pilot host. The host owns grant
/// identity, revocation, claim counts, and live source revision verification.
#[derive(Clone, PartialEq, Eq)]
pub struct Scope {
    pub grant: u64,
    pub history: bool,
    /// Host-owned revision of the allowed retained transcript. An edit,
    /// deletion, or narrowing of the retained window changes this revision.
    pub history_revision: u64,
    pub expires_at: u64,
    pub evidence: BTreeMap<String, Evidence>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Evidence {
    pub revision: u64,
    pub projection: String,
}

impl Scope {
    pub(crate) fn validate(&self, now: u64) -> bool {
        self.grant != 0
            && (!self.history || self.history_revision != 0)
            && self.expires_at > now
            && self.expires_at - now <= MAX_GRANT_SECONDS
            && self.evidence.len() <= MAX_EVIDENCE
            && self.evidence.iter().all(|(id, evidence)| {
                !id.is_empty()
                    && id.len() <= MAX_ID_BYTES
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                    && !evidence.projection.is_empty()
                    && evidence.projection.len() <= MAX_EVIDENCE_BYTES
            })
            && self
                .evidence
                .iter()
                .map(|(id, evidence)| id.len() + evidence.projection.len())
                .sum::<usize>()
                <= MAX_EVIDENCE_BYTES
    }

    /// A native thread retains all previously disclosed evidence. Require
    /// exact projection bytes and source revisions for every retained record.
    pub(crate) fn permits_retained(&self, retained: &Self) -> bool {
        self.history
            && retained.history
            && self.history_revision == retained.history_revision
            && self.grant == retained.grant
            && self.expires_at == retained.expires_at
            && retained
                .evidence
                .iter()
                .all(|(id, evidence)| self.evidence.get(id) == Some(evidence))
    }

    /// Call only with retained scope that passed `permits_retained` or with no
    /// retained scope for a fresh thread. Recheck the final serialized budget.
    pub(crate) fn new_evidence<'a>(
        &'a self,
        retained: Option<&Self>,
    ) -> Vec<(&'a String, &'a Evidence)> {
        self.evidence
            .iter()
            .filter(|(id, evidence)| {
                retained.and_then(|scope| scope.evidence.get(*id)) != Some(*evidence)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(revision: u64, projection: &str) -> Evidence {
        Evidence {
            revision,
            projection: projection.into(),
        }
    }

    fn reviewed() -> Scope {
        Scope {
            grant: 1,
            history: true,
            history_revision: 1,
            expires_at: 200,
            evidence: BTreeMap::from([("sales".into(), evidence(1, "columns: amount"))]),
        }
    }

    #[test]
    fn unchanged_evidence_is_omitted_and_new_evidence_is_sent() {
        let retained = reviewed();
        assert!(retained.validate(100));
        assert!(retained.permits_retained(&retained));
        assert!(retained.new_evidence(Some(&retained)).is_empty());

        let mut current = retained.clone();
        current
            .evidence
            .insert("returns".into(), evidence(4, "columns: ref"));
        assert!(current.permits_retained(&retained));
        let delta = current.new_evidence(Some(&retained));
        assert_eq!(delta.len(), 1);
        assert_eq!(delta[0].0, "returns");
        assert_eq!(current.new_evidence(None).len(), 2);
    }

    #[test]
    fn an_omitted_or_changed_projection_or_revision_cannot_be_retained() {
        let retained = reviewed();
        for replacement in [
            None,
            Some(evidence(2, "columns: amount")),
            Some(evidence(1, "columns: amount, tax")),
        ] {
            let mut current = retained.clone();
            current.evidence.remove("sales");
            if let Some(replacement) = replacement {
                current.evidence.insert("sales".into(), replacement);
            }
            assert!(!current.permits_retained(&retained));
        }
    }

    #[test]
    fn both_turns_must_include_history_and_share_the_grant() {
        let retained = reviewed();
        let mut omitted = retained.clone();
        omitted.history = false;
        let mut renewed = retained.clone();
        renewed.grant += 1;
        let mut extended = retained.clone();
        extended.expires_at += 1;
        let mut narrowed = retained.clone();
        narrowed.history_revision += 1;

        assert!(!retained.permits_retained(&omitted));
        assert!(!omitted.permits_retained(&retained));
        assert!(!renewed.permits_retained(&retained));
        assert!(!extended.permits_retained(&retained));
        assert!(!narrowed.permits_retained(&retained));
    }

    #[test]
    fn scope_validates_grant_duration_and_evidence_byte_budgets() {
        let mut scope = reviewed();
        assert!(scope.validate(199));
        assert!(!scope.validate(200));
        scope.expires_at = MAX_GRANT_SECONDS + 101;
        assert!(!scope.validate(100));
        scope.expires_at -= 1;
        assert!(scope.validate(100));

        scope.grant = 0;
        assert!(!scope.validate(100));
        scope.grant = 1;
        scope.evidence.insert("a\nb".into(), evidence(1, "text"));
        assert!(!scope.validate(100));
        scope.evidence.clear();
        scope.evidence.insert(
            "a".into(),
            evidence(1, &"é".repeat(MAX_EVIDENCE_BYTES / 2 - 1)),
        );
        assert!(scope.validate(100));
        scope.evidence.insert("b".into(), evidence(1, "x"));
        assert!(!scope.validate(100));
        scope.evidence = (0..=MAX_EVIDENCE)
            .map(|index| (index.to_string(), evidence(1, "x")))
            .collect();
        assert!(!scope.validate(100));
    }
}
