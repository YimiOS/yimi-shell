//! NSS enumeration includes local and directory accounts; never show system identities.
use std::{fs, process::Command};
#[derive(Debug, PartialEq)]
pub struct User {
    pub login: String,
    pub name: String,
}
impl User {
    pub fn initial(&self) -> String {
        self.name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .collect()
    }
}
fn parse(text: &str, uid_min: u32) -> Vec<User> {
    let mut users = Vec::new();
    for line in text.lines() {
        let fields: Vec<_> = line.split(':').collect();
        if fields.len() != 7 {
            continue;
        }
        let Ok(uid) = fields[2].parse::<u32>() else {
            continue;
        };
        if uid < uid_min
            || uid == 65534
            || fields[0].is_empty()
            || fields[6].is_empty()
            || fields[6].ends_with("/nologin")
            || fields[6].ends_with("/false")
        {
            continue;
        }
        let name = fields[4].split(',').next().unwrap_or("").trim();
        users.push(User {
            login: fields[0].into(),
            name: if name.is_empty() {
                fields[0].into()
            } else {
                name.into()
            },
        });
    }
    users.sort_by(|a, b| a.login.cmp(&b.login));
    users.dedup_by(|a, b| a.login == b.login);
    users
}
pub fn discover() -> Vec<User> {
    let uid_min = fs::read_to_string("/etc/login.defs")
        .unwrap_or_default()
        .lines()
        .find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some("UID_MIN"))
                .then(|| words.next()?.parse().ok())
                .flatten()
        })
        .unwrap_or(1000);
    let text = Command::new("getent")
        .arg("passwd")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_else(|| fs::read_to_string("/etc/passwd").unwrap_or_default());
    parse(&text, uid_min)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lists_human_accounts_with_display_name_and_filters_services() {
        let users = parse("root:x:0:0:root:/root:/bin/bash\nalice:x:1000:1000:Alice,Office:/home/alice:/bin/bash\nsvc:x:1001:1001:Service:/srv:/usr/sbin/nologin\nbob:x:1002:1002::/home/bob:/bin/zsh\nnobody:x:65534:65534:Nobody:/:/bin/bash\nbroken\n", 1000);
        assert_eq!(
            users,
            vec![
                User {
                    login: "alice".into(),
                    name: "Alice".into()
                },
                User {
                    login: "bob".into(),
                    name: "bob".into()
                }
            ]
        );
    }
    #[test]
    fn honors_distribution_uid_min_and_unicode() {
        let users = parse("lin:x:500:500:林:/home/lin:/bin/sh", 500);
        assert_eq!(users[0].initial(), "林");
        assert!(parse("lin:x:500:500:林:/home/lin:/bin/sh", 1000).is_empty());
    }
}
