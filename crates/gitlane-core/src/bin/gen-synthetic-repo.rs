//! Deterministic synthetic large-repo generator (merge-heavy history).
//!
//! Usage: gen-synthetic-repo --out <dir> [--commits 100000] [--branches 600]
//!                           [--merge-ratio 0.35] [--seed 42]
//!
//! Writes one `git fast-import` stream. Standalone: calls `git` directly.

use std::collections::BTreeMap;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub struct GenOpts {
    pub out: PathBuf,
    pub commits: usize,
    pub branches: usize,
    pub merge_ratio: f64,
    pub seed: u64,
}

impl Default for GenOpts {
    fn default() -> Self {
        GenOpts {
            out: PathBuf::new(),
            commits: 100_000,
            branches: 600,
            merge_ratio: 0.35,
            seed: 42,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenSummary {
    pub commits: usize,
    pub merges: usize,
    pub remote_branches: usize,
    pub local_branches: usize,
    pub max_open_branches: usize,
    pub max_closed_branch_len: usize,
}

/// xorshift64* PRNG.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let s = seed ^ 0x9E37_79B9_7F4A_7C15;
        Rng(if s == 0 { 0x1234_5678_9ABC_DEF1 } else { s })
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 11) % n as u64) as usize
    }
}

struct OpenBranch {
    name: String,
    tip: usize,
    made: usize,
    target: usize,
    synced: usize,
    /// Files this branch changed since it left main, with their latest content.
    files: BTreeMap<String, String>,
    /// How much of the main change log was already merged into this branch.
    main_seen: usize,
}

/// A file change: (path, content).
type Edit = (String, String);

const EPOCH: u64 = 1_577_836_800; // 2020-01-01T00:00:00Z
const IDENT: &str = "Gitlane Synth <synth@example.com>";
const MIN_OPEN: usize = 8;
const MAX_OPEN: usize = 12;
const TMP_REF: &str = "refs/gen/tmp";

fn git_cmd(git: &Path, dir: &Path) -> Command {
    let mut c = Command::new(git);
    c.current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C");
    c
}

fn run_git(git: &Path, dir: &Path, args: &[&str]) -> io::Result<()> {
    let out = git_cmd(git, dir).args(args).output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        )))
    }
}

struct Stream<W: Write> {
    w: W,
    rng: Rng,
    time: u64,
    next_mark: usize,
}

impl<W: Write> Stream<W> {
    /// Emits a commit; returns its mark.
    fn commit(
        &mut self,
        refname: &str,
        parents: &[usize],
        msg: &str,
        edit_files: bool,
        carried: &[Edit],
    ) -> io::Result<(usize, Vec<Edit>)> {
        let mark = self.next_mark;
        self.next_mark += 1;
        self.time += 1 + self.rng.below(600) as u64;
        let ts = EPOCH + self.time;
        writeln!(self.w, "commit {refname}")?;
        writeln!(self.w, "mark :{mark}")?;
        writeln!(self.w, "author {IDENT} {ts} +0000")?;
        writeln!(self.w, "committer {IDENT} {ts} +0000")?;
        writeln!(self.w, "data {}\n{}", msg.len(), msg)?;
        if let Some(p) = parents.first() {
            writeln!(self.w, "from :{p}")?;
        }
        for p in parents.iter().skip(1) {
            writeln!(self.w, "merge :{p}")?;
        }
        let mut edits: Vec<Edit> = Vec::new();
        for (path, content) in carried {
            writeln!(self.w, "M 100644 inline {path}\ndata {}\n{}", content.len(), content)?;
            edits.push((path.clone(), content.clone()));
        }
        if edit_files {
            let nfiles = 1 + self.rng.below(3);
            for _ in 0..nfiles {
                let n = self.rng.below(2000);
                let nlines = 3 + self.rng.below(4);
                let mut content = String::new();
                for l in 0..nlines {
                    content.push_str(&format!(
                        "rev {mark} line {l} value {}\n",
                        self.rng.below(1_000_000)
                    ));
                }
                let path = format!("src/d{}/file_{n}.txt", n % 50);
                writeln!(self.w, "M 100644 inline {path}\ndata {}\n{}", content.len(), content)?;
                edits.push((path, content));
            }
        }
        writeln!(self.w)?;
        Ok((mark, edits))
    }
}

pub fn generate(opts: &GenOpts, git: &Path) -> io::Result<GenSummary> {
    if opts.commits == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "--commits must be > 0"));
    }
    if opts.out.exists() && std::fs::read_dir(&opts.out)?.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists and is not empty", opts.out.display()),
        ));
    }
    std::fs::create_dir_all(&opts.out)?;
    run_git(git, &opts.out, &["init", "-q", "--initial-branch=main"])?;

    let mut child = git_cmd(git, &opts.out)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let stdin = child.stdin.take().expect("piped stdin");
    let mut s = Stream {
        w: BufWriter::with_capacity(1 << 20, stdin),
        rng: Rng::new(opts.seed),
        time: 0,
        next_mark: 1,
    };

    let mut commits = 0usize;
    let mut merges = 0usize;
    let mut branch_id = 0usize;
    let mut open: Vec<OpenBranch> = Vec::new();
    let mut merged: Vec<(String, usize)> = Vec::new();

    // Every change that landed on main, in order (sync merges replay the part a branch lacks).
    let mut main_log: Vec<Edit> = Vec::new();
    let (mut main_tip, e) = s.commit("refs/heads/main", &[], "root commit\n", true, &[])?;
    main_log.extend(e);
    commits += 1;
    let mut max_open = 0usize;
    let mut max_closed_len = 0usize;

    while commits < opts.commits {
        let deficit = opts.merge_ratio * (commits as f64 + 1.0) - merges as f64;
        let behind = deficit >= 0.5;
        let finished: Vec<usize> = (0..open.len())
            .filter(|&i| open[i].made >= open[i].target)
            .collect();
        let unfinished: Vec<usize> = (0..open.len())
            .filter(|&i| open[i].made < open[i].target)
            .collect();
        let syncable: Vec<usize> = (0..open.len())
            .filter(|&i| open[i].synced != main_tip)
            .collect();
        let r = s.rng.below(100);

        if open.len() < MIN_OPEN || (!behind && (15..25).contains(&r) && open.len() < MAX_OPEN) {
            // Start a new branch (its first commit counts).
            let target = match s.rng.below(100) {
                0..=39 => 1 + s.rng.below(3),
                40..=79 => 4 + s.rng.below(7),
                _ => 11 + s.rng.below(10),
            };
            let name = format!("feature/b{branch_id}");
            branch_id += 1;
            let (tip, e) =
                s.commit(TMP_REF, &[main_tip], &format!("{name}: change 1\n"), true, &[])?;
            open.push(OpenBranch {
                name,
                tip,
                made: 1,
                target,
                synced: main_tip,
                files: e.into_iter().collect(),
                main_seen: main_log.len(),
            });
            max_open = max_open.max(open.len());
        } else if behind && !finished.is_empty() && (r < 50 || syncable.is_empty()) {
            // PR merge: branch -> main, closing the branch.
            let i = finished[s.rng.below(finished.len())];
            let b = open.swap_remove(i);
            let msg = format!("Merge branch '{}'\n", b.name);
            let carried: Vec<Edit> = b.files.into_iter().collect();
            let (tip, _) =
                s.commit("refs/heads/main", &[main_tip, b.tip], &msg, false, &carried)?;
            main_tip = tip;
            main_log.extend(carried);
            merges += 1;
            max_closed_len = max_closed_len.max(b.made);
            merged.push((b.name, b.tip));
        } else if behind && !syncable.is_empty() {
            // Sync merge: main -> open branch, branch stays open.
            let i = syncable[s.rng.below(syncable.len())];
            let b = &mut open[i];
            let msg = format!("Merge main into '{}'\n", b.name);
            let incoming: BTreeMap<String, String> =
                main_log[b.main_seen..].iter().cloned().collect();
            let carried: Vec<Edit> = incoming.into_iter().collect();
            b.tip = s.commit(TMP_REF, &[b.tip, main_tip], &msg, false, &carried)?.0;
            b.files.extend(carried);
            b.main_seen = main_log.len();
            b.synced = main_tip;
            merges += 1;
        } else if r < 15 || unfinished.is_empty() {
            let msg = format!("main: change {commits}\n");
            let (tip, e) = s.commit("refs/heads/main", &[main_tip], &msg, true, &[])?;
            main_tip = tip;
            main_log.extend(e);
        } else {
            let i = unfinished[s.rng.below(unfinished.len())];
            let b = &mut open[i];
            b.made += 1;
            let msg = format!("{}: change {}\n", b.name, b.made);
            let (tip, e) = s.commit(TMP_REF, &[b.tip], &msg, true, &[])?;
            b.tip = tip;
            b.files.extend(e);
        }
        commits += 1;
    }

    // Remote refs: all still-open branches, plus a sample of merged ones, plus main.
    let mut remote: Vec<(String, usize)> = open.iter().map(|b| (b.name.clone(), b.tip)).collect();
    let want = opts.branches.saturating_sub(open.len() + 1).min(merged.len());
    for k in 0..want {
        let j = k + s.rng.below(merged.len() - k);
        merged.swap(k, j);
        remote.push(merged[k].clone());
    }
    let mut local = 0usize;
    for (name, tip) in &remote {
        writeln!(s.w, "reset refs/remotes/origin/{name}\nfrom :{tip}\n")?;
    }
    writeln!(s.w, "reset refs/remotes/origin/main\nfrom :{main_tip}\n")?;
    // ~10% of the remote branches also exist locally.
    for (name, tip) in &remote {
        if s.rng.below(10) == 0 {
            writeln!(s.w, "reset refs/heads/{name}\nfrom :{tip}\n")?;
            local += 1;
        }
    }
    s.w.flush()?;
    drop(s);
    let status = child.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!("git fast-import failed: {status}")));
    }

    run_git(git, &opts.out, &["update-ref", "-d", TMP_REF])?;
    run_git(git, &opts.out, &["reset", "-q", "--hard", "main"])?;
    run_git(git, &opts.out, &["commit-graph", "write", "--reachable"])?;

    Ok(GenSummary {
        commits,
        merges,
        remote_branches: remote.len() + 1,
        local_branches: local,
        max_open_branches: max_open,
        max_closed_branch_len: max_closed_len,
    })
}

fn parse_args(args: &[String]) -> Result<GenOpts, String> {
    let mut o = GenOpts::default();
    let mut have_out = false;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or_else(|| format!("missing value for {flag}"));
        match flag.as_str() {
            "--out" => {
                o.out = PathBuf::from(val()?);
                have_out = true;
            }
            "--commits" => o.commits = val()?.parse().map_err(|e| format!("--commits: {e}"))?,
            "--branches" => o.branches = val()?.parse().map_err(|e| format!("--branches: {e}"))?,
            "--merge-ratio" => {
                o.merge_ratio = val()?.parse().map_err(|e| format!("--merge-ratio: {e}"))?
            }
            "--seed" => o.seed = val()?.parse().map_err(|e| format!("--seed: {e}"))?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if !have_out {
        return Err("--out <dir> is required".into());
    }
    Ok(o)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = match parse_args(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: {e}\nusage: gen-synthetic-repo --out <dir> [--commits N] [--branches N] [--merge-ratio F] [--seed N]");
            std::process::exit(2);
        }
    };
    match generate(&opts, Path::new("git")) {
        Ok(s) => println!(
            "generated {}: commits={} merges={} remote_branches={} local_branches={} max_open={} max_closed_len={}",
            opts.out.display(),
            s.commits,
            s.merges,
            s.remote_branches,
            s.local_branches,
            s.max_open_branches,
            s.max_closed_branch_len
        ),
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_out(dir: &Path, args: &[&str]) -> String {
        let o = git_cmd(Path::new("git"), dir).args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    }

    fn gen(dir: &Path) -> GenSummary {
        let opts = GenOpts {
            out: dir.join("repo"),
            commits: 2000,
            branches: 40,
            seed: 7,
            ..GenOpts::default()
        };
        generate(&opts, Path::new("git")).unwrap()
    }

    #[test]
    fn small_repo_matches_shape() {
        let tmp = tempfile::tempdir().unwrap();
        let summary = gen(tmp.path());
        let repo = tmp.path().join("repo");
        assert_eq!(git_out(&repo, &["rev-list", "--all", "--count"]), "2000");
        let merges: usize = git_out(&repo, &["rev-list", "--all", "--merges", "--count"])
            .parse()
            .unwrap();
        assert!((500..=900).contains(&merges), "merges={merges}");
        assert_eq!(summary.commits, 2000);
        assert_eq!(summary.merges, merges);
        let remotes = git_out(&repo, &["for-each-ref", "refs/remotes/origin"]);
        assert!(remotes.lines().count() >= 1);
        assert_eq!(remotes.lines().count(), summary.remote_branches);
        assert!(summary.max_open_branches >= 6, "{summary:?}");
        assert!(summary.max_closed_branch_len >= 5, "{summary:?}");
        let graph = git_out(&repo, &["log", "--graph", "--oneline", "--all"]);
        let cols = graph
            .lines()
            .map(|l| {
                l.chars()
                    .take_while(|c| !c.is_alphanumeric())
                    .filter(|c| matches!(c, '*' | '|'))
                    .count()
            })
            .max()
            .unwrap();
        assert!(cols >= 4, "max graph columns {cols}");
        git_out(&repo, &["fsck", "--no-progress"]);

        let tmp2 = tempfile::tempdir().unwrap();
        gen(tmp2.path());
        assert_eq!(
            git_out(&repo, &["rev-parse", "main"]),
            git_out(&tmp2.path().join("repo"), &["rev-parse", "main"])
        );
    }

    #[test]
    fn merges_change_the_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let opts = GenOpts {
            out: tmp.path().join("repo"),
            commits: 500,
            branches: 20,
            seed: 7,
            ..GenOpts::default()
        };
        generate(&opts, Path::new("git")).unwrap();
        let repo = tmp.path().join("repo");
        let merges = git_out(&repo, &["rev-list", "--all", "--merges"]);
        let (mut total, mut changed) = (0, 0);
        for m in merges.lines() {
            total += 1;
            let first_parent = format!("{m}^1");
            if !git_out(&repo, &["diff-tree", "--name-only", "-r", &first_parent, m]).is_empty() {
                changed += 1;
            }
        }
        assert!(total > 0);
        assert!(changed * 10 >= total * 9, "{changed} of {total} merges change the tree");
    }

    #[test]
    fn refuses_non_empty_dir() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("x"), "1").unwrap();
        let opts = GenOpts { out: tmp.path().to_path_buf(), ..GenOpts::default() };
        assert!(generate(&opts, Path::new("git")).is_err());
    }
}
