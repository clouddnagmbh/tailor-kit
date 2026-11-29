// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Tailor Authors

//! `.mailmap`: the names and emails the kit shows equal what `git log --use-mailmap` (`%aN %aE
//! %cN %cE`) and `git blame` print; what the kit writes keeps the raw identity.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use common::*;
use tk_git_types::graph::GitGraphQuery;

fn have_git() -> bool {
    Command::new("git").arg("--version").output().is_ok()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Commits `file` with this author and committer, `n` seconds after the epoch of the fixture.
fn commit_as(
    dir: &Path,
    file: &str,
    text: &str,
    author: (&str, &str),
    committer: (&str, &str),
    n: u32,
) {
    write(dir, file, text);
    git(dir, &["add", file]);
    let date = format!("{} +0000", 1_700_000_000 + n);
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["commit", "-q", "-m", &format!("commit {n}")])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", author.0)
        .env("GIT_AUTHOR_EMAIL", author.1)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_NAME", committer.0)
        .env("GIT_COMMITTER_EMAIL", committer.1)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const MAILMAP: &str = "\
# name only: same email, proper name
Proper Ann <ann@old.example>
# email only
<bob@new.example> <bob@old.example>
# name and email
Dee New <dee@new.example> <dee@old.example>
# the email match ignores case
Eve Proper <eve@x.example> <EVE@OLD.example>
# the name has to match too
Carl Right <carl@right.example> Carl Wrong <carl@old.example>
";

/// Six commits by different people; every one touches `f` so blame sees them all.
fn fixture(dir: &Path) {
    tk_git::init(dir, &opts()).unwrap();
    let c = ("Committer Zed", "zed@old.example");
    let people = [
        ("Ann Old", "ann@old.example"),
        ("Bob Old", "bob@old.example"),
        ("Dee Old", "dee@old.example"),
        ("Eve Old", "eve@old.example"),
        ("Carl Wrong", "carl@old.example"),
        ("Carl Other", "carl@old.example"),
        ("Fay Old", "fay@old.example"),
    ];
    let mut text = String::new();
    for (i, who) in people.iter().enumerate() {
        text.push_str(&format!("line {i}\n"));
        let committer = if i % 2 == 0 { *who } else { c };
        commit_as(dir, "f", &text, *who, committer, i as u32);
    }
}

fn expected_log(dir: &Path) -> Vec<(String, String, String)> {
    git(
        dir,
        &["log", "--use-mailmap", "--format=%H|%aN <%aE>|%cN <%cE>"],
    )
    .lines()
    .map(|l| {
        let mut p = l.splitn(3, '|');
        (
            p.next().unwrap().to_owned(),
            p.next().unwrap().to_owned(),
            p.next().unwrap().to_owned(),
        )
    })
    .collect()
}

/// `git blame --porcelain`: commit → (author, author-mail, committer).
fn git_blame_authors(dir: &Path) -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    let mut current = String::new();
    let mut author = String::new();
    for line in git(dir, &["blame", "--porcelain", "HEAD", "--", "f"]).lines() {
        let first = line.split(' ').next().unwrap_or("");
        if first.len() == 40 && first.bytes().all(|b| b.is_ascii_hexdigit()) {
            current = first.to_owned();
        } else if let Some(a) = line.strip_prefix("author ") {
            author = a.to_owned();
        } else if let Some(m) = line.strip_prefix("author-mail ") {
            out.insert(
                current.clone(),
                (author.clone(), m.trim_matches(['<', '>']).to_owned()),
            );
        }
    }
    out
}

fn check_all(dir: &Path) {
    let repo = reopen(dir);
    let expected = expected_log(dir);
    assert_eq!(expected.len(), 7);
    // Every mapped value must differ from the raw one somewhere, or the test proves nothing.
    let raw = git(
        dir,
        &["log", "--no-use-mailmap", "--format=%an <%ae>|%cn <%ce>"],
    );
    let shown: Vec<String> = expected
        .iter()
        .map(|e| format!("{}|{}", e.1, e.2))
        .collect();
    assert_ne!(
        raw.lines().collect::<Vec<_>>(),
        shown.iter().map(String::as_str).collect::<Vec<_>>()
    );

    // log: author names
    let log = repo.log(100).unwrap();
    for (c, (oid, a, _)) in log.iter().zip(&expected) {
        assert_eq!(&c.oid, oid);
        assert_eq!(format!("{} <", c.author), a[..c.author.len() + 2]);
    }
    // commit_info: author and committer, name and email
    for (oid, a, c) in &expected {
        let info = repo.commit_info(oid).unwrap();
        assert_eq!(&format!("{} <{}>", info.author.name, info.author.email), a);
        assert_eq!(
            &format!("{} <{}>", info.committer.name, info.committer.email),
            c
        );
    }
    // graph: name and email
    let graph = repo
        .commit_graph(&GitGraphQuery {
            skip: 0,
            limit: 100,
            refs: None,
        })
        .unwrap();
    assert_eq!(graph.commits.len(), 7);
    for g in &graph.commits {
        let want = &expected.iter().find(|e| e.0 == g.commit.oid).unwrap().1;
        assert_eq!(&format!("{} <{}>", g.commit.author, g.email), want);
    }
    // file history
    for f in repo.file_log("/f", 100).unwrap() {
        let want = &expected.iter().find(|e| e.0 == f.commit.oid).unwrap().1;
        assert_eq!(
            &format!("{} <", f.commit.author),
            &want[..f.commit.author.len() + 2]
        );
    }
    // blame: git's `author` field
    let blame = repo.blame("HEAD", "/f").unwrap();
    let want = git_blame_authors(dir);
    assert_eq!(want.len(), 7);
    for h in &blame.hunks {
        let (name, _) = &want[&h.commit.oid];
        assert_eq!(&h.commit.author, name, "blame {}", h.commit.oid);
    }
}

#[test]
fn the_worktree_mailmap_maps_like_git() {
    if !have_git() {
        eprintln!("SKIPPED: git is not installed");
        return;
    }
    let t = tmp("mailmap-worktree");
    let dir = t.path();
    fixture(dir);
    write(dir, ".mailmap", MAILMAP);
    check_all(dir);
    // The five cases, spelled out.
    let by = |n: &str| -> String {
        expected_log(dir)
            .into_iter()
            .find(|e| e.1.contains(n))
            .map(|e| e.1)
            .unwrap_or_default()
    };
    assert_eq!(by("Proper Ann"), "Proper Ann <ann@old.example>");
    assert_eq!(by("Bob Old"), "Bob Old <bob@new.example>");
    assert_eq!(by("Dee New"), "Dee New <dee@new.example>");
    assert_eq!(by("Eve Proper"), "Eve Proper <eve@x.example>");
    assert_eq!(by("Carl Right"), "Carl Right <carl@right.example>");
}

#[test]
fn mailmap_file_and_blob_in_the_config_map_like_git() {
    if !have_git() {
        eprintln!("SKIPPED: git is not installed");
        return;
    }
    let t = tmp("mailmap-file");
    let dir = t.path();
    fixture(dir);
    let file = dir.join("elsewhere-mailmap");
    std::fs::write(
        &file,
        "Fay Mapped <fay@x.example> <fay@old.example>\nProper Ann <ann@old.example>\n",
    )
    .unwrap();
    append_config(
        dir,
        &format!(
            "[mailmap]\n\tfile = {}\n",
            file.display().to_string().replace('\\', "/")
        ),
    );
    check_all(dir);
    assert!(
        expected_log(dir)
            .iter()
            .any(|e| e.1 == "Fay Mapped <fay@x.example>")
    );

    // mailmap.blob: a committed file, no worktree .mailmap.
    let t = tmp("mailmap-blob");
    let dir = t.path();
    fixture(dir);
    write(dir, "mm", "Dee New <dee@new.example> <dee@old.example>\n");
    git(dir, &["add", "mm"]);
    let id = git(dir, &["rev-parse", ":mm"]);
    // `mm` is only in the index; the blob exists in the object store.
    append_config(dir, &format!("[mailmap]\n\tblob = {}\n", id.trim()));
    check_all(dir);
}

#[test]
fn what_the_kit_writes_keeps_the_raw_identity() {
    if !have_git() {
        eprintln!("SKIPPED: git is not installed");
        return;
    }
    let t = tmp("mailmap-write");
    let dir = t.path();
    tk_git::init(dir, &opts()).unwrap();
    append_config(dir, "[user]\n\tname = Ann Old\n\temail = ann@old.example\n");
    write(dir, ".mailmap", "Proper Ann <ann@old.example>\n");
    write(dir, "f", "one\n");
    let repo = reopen(dir);
    let made = repo.commit("first", &paths(&["f"]), None).unwrap();
    // The object holds what the author configured ...
    let raw = git(dir, &["cat-file", "-p", &made.oid]);
    assert!(raw.contains("author Ann Old <ann@old.example>"), "{raw}");
    assert!(raw.contains("committer Ann Old <ann@old.example>"), "{raw}");
    // ... and so does a second commit.
    write(dir, "f", "two\n");
    let second = reopen(dir).commit("second", &paths(&["f"]), None).unwrap();
    let raw = git(dir, &["cat-file", "-p", &second.oid]);
    assert!(raw.contains("author Ann Old <ann@old.example>"), "{raw}");
    // Display is mapped, as `git log --use-mailmap` shows it.
    let info = reopen(dir).commit_info(&second.oid).unwrap();
    assert_eq!(info.author.name, "Proper Ann");
    assert_eq!(info.author.email, "ann@old.example");
    assert_eq!(
        git(dir, &["log", "-1", "--use-mailmap", "--format=%aN <%aE>"]).trim(),
        "Proper Ann <ann@old.example>"
    );
}

#[test]
fn a_bare_repository_reads_head_mailmap() {
    if !have_git() {
        eprintln!("SKIPPED: git is not installed");
        return;
    }
    // The kit opens work trees only; this pins the gix behaviour the kit relies on for the
    // `mailmap.blob`/`HEAD:.mailmap` sources.
    let t = tmp("mailmap-bare-src");
    let dir = t.path();
    fixture(dir);
    write(dir, ".mailmap", MAILMAP);
    git(dir, &["add", ".mailmap"]);
    git(
        dir,
        &[
            "-c",
            "user.name=x",
            "-c",
            "user.email=x@x",
            "commit",
            "-q",
            "-m",
            "map",
        ],
    );
    let b = tmp("mailmap-bare");
    let bare_dir = b.path().join("b.git");
    git(
        dir,
        &[
            "clone",
            "-q",
            "--bare",
            dir.to_str().unwrap(),
            bare_dir.to_str().unwrap(),
        ],
    );
    let repo = gix::open(&bare_dir).unwrap();
    assert!(repo.is_bare());
    let map = repo.open_mailmap();
    let sig = gix::actor::Signature {
        name: "Dee Old".into(),
        email: "dee@old.example".into(),
        time: gix::date::Time::new(0, 0),
    };
    let mut buf = gix::date::parse::TimeBuf::default();
    let got = map.try_resolve(sig.to_ref(&mut buf)).unwrap();
    assert_eq!(
        (got.name.to_string(), got.email.to_string()),
        ("Dee New".into(), "dee@new.example".into())
    );
}
