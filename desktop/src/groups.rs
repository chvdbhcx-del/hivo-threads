//! «Группы аккаунтов» (from Hivogram): named sets of accounts. The one picked on the rail leaves only
//! its accounts there and in «Входящие» and «Все чаты»; «Все» shows everything again. A group may keep
//! its notifications off, or have quiet hours of its own in place of the common ones. An account is in
//! one group at most. The accounts of the other groups go on working: only the lists are filtered.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::{night, COLORS};

pub const GROUPS_MAX: usize = 20;
const NAME_MAX: usize = 32;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub color: String,
    pub accounts: Vec<String>,
    /// off: no notifications of new messages from its accounts
    pub notify: bool,
    /// its own quiet hours in place of the common ones
    pub quiet: bool,
    pub quiet_from: String,
    pub quiet_to: String,
}

impl Default for Group {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            color: COLORS[0].into(),
            accounts: Vec::new(),
            notify: true,
            quiet: false,
            quiet_from: "22:00".into(),
            quiet_to: "08:00".into(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Groups {
    pub list: Vec<Group>,
    /// the group the rail shows, "" = every account
    pub current: String,
}

fn id_ok(id: &str) -> bool {
    (1..=24).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric())
}

impl Groups {
    /// The list as it is kept: known accounts, each in one group (the first that names it), real
    /// colours and times, no two groups with one id. A group is shown only while it is there.
    pub fn cleaned(self, known: &HashSet<String>) -> Self {
        let mut taken = HashSet::new();
        let mut ids = HashSet::new();
        let list: Vec<Group> = self
            .list
            .into_iter()
            .filter(|g| id_ok(&g.id) && ids.insert(g.id.clone()))
            .take(GROUPS_MAX)
            .enumerate()
            .map(|(i, g)| {
                let name: String = g.name.trim().chars().take(NAME_MAX).collect();
                let color_ok = g.color.len() == 7
                    && g.color.starts_with('#')
                    && g.color[1..].chars().all(|c| c.is_ascii_hexdigit());
                let (quiet_from, quiet_to) = night::clean_hours(&g.quiet_from, &g.quiet_to);
                Group {
                    name: if name.is_empty() {
                        format!("Группа {}", i + 1)
                    } else {
                        name
                    },
                    color: if color_ok {
                        g.color
                    } else {
                        COLORS[i % COLORS.len()].into()
                    },
                    accounts: g
                        .accounts
                        .into_iter()
                        .filter(|a| known.contains(a) && taken.insert(a.clone()))
                        .collect(),
                    quiet_from,
                    quiet_to,
                    ..g
                }
            })
            .collect();
        let current = if list.iter().any(|g| g.id == self.current) {
            self.current
        } else {
            String::new()
        };
        Self { list, current }
    }

    fn shown(&self) -> Option<&Group> {
        self.list.iter().find(|g| g.id == self.current)
    }

    /// The account is on the rail and in the common lists now.
    pub fn shows(&self, account: &str) -> bool {
        self.shown()
            .is_none_or(|g| g.accounts.iter().any(|a| a == account))
    }

    pub fn of(&self, account: &str) -> Option<&Group> {
        self.list
            .iter()
            .find(|g| g.accounts.iter().any(|a| a == account))
    }

    /// Moves the account into the group `id`, out of any other ("" or an unknown id: into none).
    pub fn put(&mut self, account: &str, id: &str) {
        for g in &mut self.list {
            g.accounts.retain(|a| a != account);
            if g.id == id {
                g.accounts.push(account.into());
            }
        }
    }

    /// An account is opened: the rail must show it, so a group without it gives way to «Все».
    pub fn reveal(&mut self, account: &str) {
        if !self.shows(account) {
            self.current.clear();
        }
    }

    /// Accounts that got other ids here (a backup from a phone).
    pub fn renamed(mut self, ids: &HashMap<String, String>) -> Self {
        for a in self.list.iter_mut().flat_map(|g| g.accounts.iter_mut()) {
            if let Some(id) = ids.get(a) {
                a.clone_from(id);
            }
        }
        self
    }
}

/// When no notification of a new message comes, in minutes of the day ((0, 0) = never does one come):
/// the group's own rule, else the common quiet hours.
pub fn silence(group: Option<&Group>, common: Option<(u32, u32)>) -> Option<(u32, u32)> {
    match group {
        Some(g) if !g.notify => Some((0, 0)),
        Some(g) if g.quiet => night::hours(&g.quiet_from, &g.quiet_to),
        _ => common,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, accounts: &[&str]) -> Group {
        Group {
            id: id.into(),
            name: id.into(),
            accounts: accounts.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        }
    }

    fn known() -> HashSet<String> {
        ["a", "b", "c"].map(String::from).into()
    }

    #[test]
    fn an_account_is_in_one_group_and_unknown_ones_go() {
        let mut second = group("g2", &["b", "a"]);
        second.name = "  ".into();
        second.color = "red".into();
        second.quiet_from = "7:5".into();
        let g = Groups {
            list: vec![
                group("g1", &["a", "gone"]),
                second,
                group("g1", &["c"]),
                group("<b>", &["c"]),
            ],
            current: "old".into(),
        }
        .cleaned(&known());
        assert_eq!(g.list.len(), 2);
        assert_eq!(g.list[0].accounts, ["a"]);
        assert_eq!(g.list[1].accounts, ["b"]);
        assert_eq!(g.list[1].name, "Группа 2");
        assert_eq!(g.list[1].color, COLORS[1]);
        assert_eq!(g.list[1].quiet_from, "07:05");
        assert_eq!(g.current, "", "a group that is gone is not shown");
    }

    #[test]
    fn the_picked_group_filters_and_gives_way_to_an_account_outside_it() {
        let mut g = Groups {
            list: vec![group("g1", &["a"]), group("g2", &["b"])],
            current: "g1".into(),
        };
        assert!(g.shows("a") && !g.shows("b") && !g.shows("c"));
        g.reveal("a");
        assert_eq!(g.current, "g1");
        g.put("c", "g1");
        assert!(g.shows("c"));
        g.put("a", "g2");
        assert_eq!(g.of("a").map(|x| x.id.as_str()), Some("g2"));
        assert!(!g.shows("a"));
        g.put("a", "");
        assert!(g.of("a").is_none());
        g.reveal("b");
        assert!(g.current.is_empty() && g.shows("a") && g.shows("b"));
    }

    #[test]
    fn a_group_can_be_silent_or_have_hours_of_its_own() {
        let common = Some((60, 120));
        let mut g = group("g1", &["a"]);
        assert_eq!(silence(None, common), common);
        assert_eq!(silence(Some(&g), common), common);
        g.quiet = true;
        assert_eq!(silence(Some(&g), common), Some((22 * 60, 8 * 60)));
        g.notify = false;
        assert_eq!(silence(Some(&g), None), Some((0, 0)));
        assert!(
            night::window_key(0, 0, 777).is_some(),
            "(0, 0) is the whole day"
        );
    }
}
