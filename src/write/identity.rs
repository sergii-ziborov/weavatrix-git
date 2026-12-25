//! Who commits: environment, then config. Never guessed from the computer.

use std::env;

use super::{
    reason::{Outcome, Reason},
    request::{Author, CommitTime},
};
use crate::{config::Config, error::invalid};

/// `Name <mail> seconds +zone`, as commits and reflogs hold it.
pub(super) fn committer(config: &Config, time: CommitTime) -> Outcome<String> {
    let name = known("GIT_COMMITTER_NAME", "committer.name", "user.name", config);
    line(name, mail("COMMITTER", "committer.email", config), time)
}

pub(super) fn author(author: &Author, config: &Config, time: CommitTime) -> Outcome<String> {
    match author {
        Author::Given { name, email } => line(Some(name.clone()), Some(email.clone()), time),
        Author::FromConfig => {
            let name = known("GIT_AUTHOR_NAME", "author.name", "user.name", config);
            line(name, mail("AUTHOR", "author.email", config), time)
        }
    }
}

fn mail(who: &str, own: &str, config: &Config) -> Option<String> {
    known(&format!("GIT_{who}_EMAIL"), own, "user.email", config)
        .or_else(|| env::var("EMAIL").ok().filter(|value| !value.is_empty()))
}

fn known(variable: &str, own: &str, common: &str, config: &Config) -> Option<String> {
    env::var(variable)
        .ok()
        .or_else(|| config.get(own).map(str::to_owned))
        .or_else(|| config.get(common).map(str::to_owned))
}

fn line(name: Option<String>, email: Option<String>, time: CommitTime) -> Outcome<String> {
    let clean = |value: Option<String>| {
        let value = clean(&value.unwrap_or_default());
        (!value.is_empty()).then_some(value)
    };
    let (Some(name), Some(email)) = (clean(name), clean(email)) else {
        return Err(Reason::NoIdentity.into());
    };
    let minutes = time.offset_minutes.unsigned_abs();
    if time.seconds < 0 || minutes >= 24 * 60 {
        return Err(invalid("the commit time cannot be stored").into());
    }
    let sign = if time.offset_minutes < 0 { '-' } else { '+' };
    Ok(format!(
        "{name} <{email}> {} {sign}{:02}{:02}",
        time.seconds,
        minutes / 60,
        minutes % 60
    ))
}

/// git drops these around a name, and brackets and newlines inside it. A dot
/// stays, as in "John Smith Jr."; only old versions of git cut it.
fn clean(value: &str) -> String {
    let crud = |c: char| c <= ' ' || ",:;<>\"\\'".contains(c);
    value
        .trim_matches(crud)
        .chars()
        .filter(|c| !matches!(c, '\n' | '<' | '>' | '\0'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{CommitTime, clean, line};

    #[test]
    fn names_are_cleaned_and_zones_written() {
        assert_eq!(clean(" ,\"Ada <L>\nB\"; "), "Ada LB");
        assert_eq!(clean(" Ada L. Jr. "), "Ada L. Jr.");
        let some = |text: &str| Some(text.to_owned());
        let time = |offset_minutes| CommitTime {
            seconds: 7,
            offset_minutes,
        };
        let text = line(some("A"), some("a@b"), time(-210)).unwrap();
        assert_eq!(text, "A <a@b> 7 -0330");
        let text = line(some("A"), some("a@b"), time(0)).unwrap();
        assert_eq!(text, "A <a@b> 7 +0000");
        assert!(line(some(" , "), some("a@b"), time(0)).is_err());
        assert!(line(some("A"), None, time(0)).is_err());
        assert!(line(some("A"), some("a@b"), time(1440)).is_err());
    }
}
