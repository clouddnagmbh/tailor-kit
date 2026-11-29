// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Tailor Authors

//! `.mailmap` for what the kit shows: the names and emails of authors and committers in the log,
//! the graph, blame, commit details, file history, the reflog and the changelog input go through
//! the repository's mailmap the way `git log --use-mailmap` and `git blame` do.
//!
//! The mailmap is read as Git reads it: `.mailmap` in the work tree, `mailmap.blob`, and
//! `mailmap.file` (in a bare repository `HEAD:.mailmap` stands in for the work tree file). It is
//! loaded once per [`Repo`] on first use, not per commit, and a missing or broken mailmap is an
//! empty one. Only display goes through it: commits the kit writes, the identities of rewritten
//! commits (rebase, amend, cherry-pick) and signature checks always use the raw identity of
//! the commit object.

use gix::bstr::ByteSlice;

use crate::repo::Repo;

impl Repo {
    /// The repository's mailmap, read on first use.
    fn mailmap(&self) -> &gix::mailmap::Snapshot {
        self.mailmap.get_or_init(|| self.repo.open_mailmap())
    }

    /// `(name, email)` of `signature` as shown: mapped through the mailmap, else as written.
    pub(crate) fn shown(&self, signature: gix::actor::SignatureRef<'_>) -> (String, String) {
        let resolved = self.mailmap().try_resolve(signature);
        let (name, email) = match &resolved {
            Some(s) => (s.name.as_bstr(), s.email.as_bstr()),
            None => (signature.name, signature.email),
        };
        (
            name.to_str_lossy().into_owned(),
            email.to_str_lossy().into_owned(),
        )
    }
}
