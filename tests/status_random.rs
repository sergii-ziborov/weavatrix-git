//! Seeded random work in a repository, compared with `git status` after each
//! round. `WEAVATRIX_SEEDS` runs more seeds.

mod support;

use std::fs;

use support::Fixture;

const NAMES: [&str; 14] = [
    "a",
    "b.txt",
    "c.log",
    "d.lf",
    "dir/e",
    "dir/f.log",
    "dir/sub/g",
    "dir/sub/h.txt",
    "i/j",
    "i",
    "K.txt",
    "é.txt",
    "build/o",
    "x/y/z",
];
const CONTENTS: [&[u8]; 9] = [
    b"one\ntwo\n",
    b"one\r\ntwo\r\n",
    b"one\ntwo!\n",
    b"one\r\ntwo!\r\n",
    b"",
    b"bin\0\r\n",
    b"lone\rcr\r\n",
    b"mixed\r\nends\n",
    b"seventeen bytes!\n",
];

struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % bound as u64).unwrap()
    }
}

fn operate(repo: &Fixture, random: &mut Random) {
    let name = NAMES[random.below(NAMES.len())];
    let path = repo.path.join(name);
    let content = CONTENTS[random.below(CONTENTS.len())];
    let quiet = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&repo.path)
            .output()
            .unwrap();
    };
    match random.below(16) {
        0..=4 => {
            // A file where a folder was, or the reverse.
            for parent in std::path::Path::new(name).ancestors().skip(1) {
                let parent = repo.path.join(parent);
                if parent.is_file() {
                    fs::remove_file(parent).unwrap();
                }
            }
            if path.is_dir() {
                fs::remove_dir_all(&path).unwrap();
            }
            repo.write(name, content);
        }
        5 => {
            if path.is_file() {
                fs::remove_file(path).unwrap();
            }
        }
        6 | 7 => quiet(&["add", "--", name]),
        8 => quiet(&["add", "-A"]),
        9 => quiet(&["commit", "-q", "-m", "step"]),
        10 => quiet(&["rm", "-q", "--cached", "-r", "--", name]),
        11 => quiet(&["add", "-N", "--", name]),
        12 => {
            let rules = [
                "*.log\n",
                "build/\n!keep\n",
                "dir/sub/\n",
                "",
                "i/*\n!i/j\n",
            ];
            let file = [".gitignore", "dir/.gitignore"][random.below(2)];
            if repo.path.join(file).parent().unwrap().is_dir() {
                repo.write(file, rules[random.below(rules.len())]);
            }
        }
        13 => {
            let rules = [
                "*.txt -text\n",
                "* text=auto\n",
                "*.lf eol=lf\n",
                "",
                "dir/** text\n",
            ];
            repo.write(".gitattributes", rules[random.below(rules.len())]);
        }
        14 => {
            fs::create_dir_all(repo.path.join("hollow/deep")).unwrap();
            quiet(&["stash", "-q"]);
        }
        _ => {
            // Touched, not changed.
            if path.is_file() {
                let data = fs::read(&path).unwrap();
                fs::write(path, data).unwrap();
            }
        }
    }
}

#[test]
fn random_work_matches_git_status() {
    let seeds = std::env::var("WEAVATRIX_SEEDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(3_u64);
    for seed in 0..seeds {
        let autocrlf = ["true", "false", "input"][usize::try_from(seed % 3).unwrap()];
        let repo = Fixture::new(autocrlf);
        let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ (seed * 2_654_435_761 + 1));
        for round in 0..25 {
            for _ in 0..6 {
                operate(&repo, &mut random);
            }
            repo.assert_parity(&format!("seed {seed} round {round} autocrlf {autocrlf}"));
        }
    }
}
