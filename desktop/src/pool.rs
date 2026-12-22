//! «Пул VPN и прокси»: many exits (WireGuard configs from a VPN service such as Surfshark, or a list
//! of proxies), each account that takes part gets one of them for itself, never the same one as
//! another account, and a different one every N days (7 by default).
//!
//! An exit is just a `net::Net`: the account goes online through it the way net.rs already does for
//! a proxy or a tunnel set by hand (its own browser, its own lane, fail-closed). Here only the
//! choice is made: which exit, and when it changes. main.rs does the switch: what is behind the
//! account's lane changes and its page reloads, never while it sends a broadcast, plays a call or
//! is in front of the user.
//!
//! Countries: a new IP in another country is what most often makes a service ask to sign in
//! again, so by default an account only moves to an exit of the same country. The country comes
//! from the config's file name or server name (Surfshark: `de-fra.prod.surfshark.com`), from a tag
//! after a proxy (`… DE`), or from a check of the exit's IP.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{net::Net, wg};

/// How often the exits change by default, in days.
pub const DEFAULT_DAYS: u32 = 7;
/// An account remembers this many of its last exits, and takes one of them again only when nothing
/// else is free.
const HISTORY: usize = 12;
/// Accounts that took part from the same moment do not all change in the same minute: each one is
/// later by up to this many seconds, always the same for the same account.
const SPREAD_SECS: u64 = 6 * 3600;

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Exit {
    pub id: String,
    pub net: Net,
    /// the file name, or the proxy without its login
    pub name: String,
    /// ISO country code in lower case, "" = not known yet
    #[serde(default)]
    pub country: String,
    /// What the last check of this exit found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<Seen>,
}

/// The IP an exit showed to the internet when it was last checked.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
pub struct Seen {
    pub ip: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub city: String,
    /// unix seconds
    pub at: u64,
    /// the check failed: why
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Which exit an account has now.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Slot {
    pub exit: String,
    /// unix seconds when it got this exit
    pub since: u64,
    /// its earlier exits, newest last
    #[serde(default)]
    pub used: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Pool {
    pub exits: Vec<Exit>,
    /// Change every this many days; 0 = never by itself (only «Сменить сейчас»).
    pub every_days: u32,
    /// Only to an exit of the same country.
    pub same_country: bool,
    /// account id → its exit
    pub slots: HashMap<String, Slot>,
}

impl Default for Pool {
    fn default() -> Self {
        Pool {
            exits: Vec::new(),
            every_days: DEFAULT_DAYS,
            same_country: true,
            slots: HashMap::new(),
        }
    }
}

/// Why an account in the pool has no exit, or keeps its exit past the date.
#[derive(Clone, Copy, Serialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Short {
    /// every exit is taken by other accounts
    NoneFree,
    /// none free in its country (with «та же страна»)
    NoneInCountry,
}

impl Pool {
    pub fn exit(&self, id: &str) -> Option<&Exit> {
        self.exits.iter().find(|e| e.id == id)
    }

    /// The network of an account that takes part, if it has an exit.
    pub fn net_of(&self, account: &str) -> Option<&Net> {
        let slot = self.slots.get(account)?;
        self.exit(&slot.exit).map(|e| &e.net)
    }

    /// When the account's exit changes by itself (unix seconds), `None` = never.
    pub fn next_change(&self, account: &str) -> Option<u64> {
        if self.every_days == 0 {
            return None;
        }
        let slot = self.slots.get(account)?;
        Some(slot.since + self.every_days as u64 * 86400 + spread(account))
    }

    pub fn due(&self, account: &str, now: u64) -> bool {
        self.next_change(account).is_some_and(|t| now >= t)
    }

    /// Adds exits that are not in the pool yet (same network = same exit). Returns how many.
    pub fn add(&mut self, exits: Vec<Exit>) -> usize {
        let mut n = 0;
        for e in exits {
            if self.exits.iter().any(|x| x.net == e.net) {
                continue;
            }
            self.exits.push(e);
            n += 1;
        }
        n
    }

    /// Removes an exit. Returns the accounts that had it (they need another one now).
    pub fn remove(&mut self, exit: &str) -> Vec<String> {
        self.exits.retain(|e| e.id != exit);
        let mut lost: Vec<String> = self
            .slots
            .iter()
            .filter(|(_, s)| s.exit == exit)
            .map(|(a, _)| a.clone())
            .collect();
        lost.sort();
        for s in self.slots.values_mut() {
            s.used.retain(|u| u != exit);
        }
        lost
    }

    /// The account leaves the pool.
    pub fn leave(&mut self, account: &str) {
        self.slots.remove(account);
    }

    /// Chooses the next exit for the account: free (no other account has it), not its current one,
    /// of its country when that is asked and known, and one it has not had lately if possible.
    /// `roll` picks among the equally good ones. `Err` = nothing to change to.
    pub fn choose(&self, account: &str, prefer_country: &str, roll: u64) -> Result<String, Short> {
        let cur = self.slots.get(account);
        let taken: Vec<&str> = self
            .slots
            .iter()
            .filter(|(a, _)| a.as_str() != account)
            .map(|(_, s)| s.exit.as_str())
            .collect();
        let country = match cur.and_then(|s| self.exit(&s.exit)) {
            Some(e) => e.country.clone(),
            None => prefer_country.to_string(),
        };
        let free: Vec<&Exit> = self
            .exits
            .iter()
            .filter(|e| !taken.contains(&e.id.as_str()))
            .filter(|e| cur.is_none_or(|s| s.exit != e.id))
            .collect();
        if free.is_empty() {
            return Err(Short::NoneFree);
        }
        let free: Vec<&Exit> = if self.same_country && !country.is_empty() {
            let same: Vec<&Exit> = free
                .iter()
                .copied()
                .filter(|e| e.country == country)
                .collect();
            if same.is_empty() {
                // a first exit may come from anywhere; a change keeps the country
                if cur.is_some() {
                    return Err(Short::NoneInCountry);
                }
                free
            } else {
                same
            }
        } else {
            free
        };
        // not had lately first; among those had, the one had longest ago
        let used: &[String] = cur.map(|s| s.used.as_slice()).unwrap_or(&[]);
        let age = |e: &Exit| used.iter().rposition(|u| *u == e.id);
        let fresh: Vec<&Exit> = free.iter().copied().filter(|e| age(e).is_none()).collect();
        if !fresh.is_empty() {
            return Ok(fresh[(roll % fresh.len() as u64) as usize].id.clone());
        }
        Ok(free
            .iter()
            .min_by_key(|e| age(e))
            .map(|e| e.id.clone())
            .unwrap_or_default())
    }

    /// Gives the account the exit `exit` from `now` on.
    pub fn assign(&mut self, account: &str, exit: &str, now: u64) {
        let mut used = self
            .slots
            .get(account)
            .map(|s| {
                let mut u = s.used.clone();
                u.retain(|x| x != &s.exit);
                u.push(s.exit.clone());
                u
            })
            .unwrap_or_default();
        used.retain(|x| x != exit);
        if used.len() > HISTORY {
            used.drain(..used.len() - HISTORY);
        }
        self.slots.insert(
            account.to_string(),
            Slot {
                exit: exit.to_string(),
                since: now,
                used,
            },
        );
    }

    /// What the settings page sees: never a password or a key.
    pub fn view(&self) -> View {
        let mut countries: Vec<(String, usize)> = Vec::new();
        for e in &self.exits {
            let c = if e.country.is_empty() {
                "?"
            } else {
                &e.country
            };
            match countries.iter_mut().find(|(k, _)| k == c) {
                Some((_, n)) => *n += 1,
                None => countries.push((c.to_string(), 1)),
            }
        }
        countries.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        View {
            exits: self
                .exits
                .iter()
                .map(|e| ExitView {
                    id: e.id.clone(),
                    name: e.name.clone(),
                    kind: e.net.view().kind,
                    label: e.net.view().label,
                    country: e.country.clone(),
                    seen: e.seen.clone(),
                    taken_by: self
                        .slots
                        .iter()
                        .find(|(_, s)| s.exit == e.id)
                        .map(|(a, _)| a.clone()),
                })
                .collect(),
            countries,
            every_days: self.every_days,
            same_country: self.same_country,
        }
    }

    /// The account's line in the settings page.
    pub fn badge(&self, account: &str, short: Option<Short>, waiting: Option<&str>) -> Badge {
        let slot = self.slots.get(account);
        let exit = slot.and_then(|s| self.exit(&s.exit));
        Badge {
            exit: exit.map(|e| e.id.clone()),
            name: exit.map(|e| e.name.clone()).unwrap_or_default(),
            country: exit.map(|e| e.country.clone()).unwrap_or_default(),
            seen: exit.and_then(|e| e.seen.clone()),
            since: slot.map(|s| s.since),
            next: self.next_change(account),
            short,
            waiting: waiting.map(str::to_string),
        }
    }
}

#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct ExitView {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub label: String,
    pub country: String,
    pub seen: Option<Seen>,
    /// the account that has it now
    pub taken_by: Option<String>,
}

#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct View {
    pub exits: Vec<ExitView>,
    /// country → number of exits, most first ("?" = not known)
    pub countries: Vec<(String, usize)>,
    pub every_days: u32,
    pub same_country: bool,
}

/// An account in the pool, for the settings page.
#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct Badge {
    pub exit: Option<String>,
    pub name: String,
    pub country: String,
    pub seen: Option<Seen>,
    pub since: Option<u64>,
    pub next: Option<u64>,
    /// why it has no exit / cannot change
    pub short: Option<Short>,
    /// the change is due but waits: why (a broadcast, a call, the user is in it)
    pub waiting: Option<String>,
}

fn spread(account: &str) -> u64 {
    // FNV-1a: stable across runs and builds, unlike the std hasher
    let mut h: u64 = 0xcbf29ce484222325;
    for b in account.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h % SPREAD_SECS
}

// ---------- reading what people give us ----------

/// ISO 3166-1 alpha-2 codes, the ones VPN services name servers with.
const COUNTRIES: &str = "ad ae af al am ao ar at au az ba bd be bg bh bn bo br bs bt by bz ca ch cl cm co cr cy cz de dk do dz ec ee eg es fi fr gb ge gh gr gt hk hn hr hu id ie il im in iq ir is it je jm jo jp ke kg kh kr kw kz la lb li lk lt lu lv ly ma mc md me mk mm mn mo mt mx my mz ng ni nl no np nz om pa pe ph pk pl pr pt py qa ro rs ru sa se sg si sk sn sv th tj tm tn tr tw tz ua ug uk us uy uz ve vn za";

/// A country code found in a name such as `de-fra.prod.surfshark.com`, `se-got-wg-001.conf`,
/// `NL-FREE#12.conf`, `Germany DE`; "" when there is none. "uk" is kept as "gb".
pub fn country_in(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for tok in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        // "nl1", "de12": a code with a server number after it
        let letters = tok.trim_end_matches(|c: char| c.is_ascii_digit());
        if letters.len() == 2
            && letters.chars().all(|c| c.is_ascii_lowercase())
            && COUNTRIES.split(' ').any(|c| c == letters)
        {
            return if letters == "uk" {
                "gb".into()
            } else {
                letters.into()
            };
        }
    }
    String::new()
}

fn new_id() -> String {
    let mut b = [0u8; 8];
    let _ = getrandom::getrandom(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A WireGuard config file as the user picked it.
pub fn exit_from_conf(file_name: &str, text: &str) -> Result<Exit, String> {
    let net = Net::Wg {
        conf: text.to_string(),
    }
    .normalized()
    .map_err(|e| format!("{file_name}: {e}"))?;
    let endpoint = match &net {
        Net::Wg { conf } => wg::parse(conf).map(|c| c.endpoint).unwrap_or_default(),
        _ => String::new(),
    };
    let stem = file_name
        .trim_end_matches(".conf")
        .trim_end_matches(".txt")
        .to_string();
    let mut country = country_in(&stem);
    if country.is_empty() {
        country = country_in(endpoint.split(':').next().unwrap_or(""));
    }
    Ok(Exit {
        id: new_id(),
        net,
        name: if stem.is_empty() { endpoint } else { stem },
        country,
        seen: None,
    })
}

/// A list of proxies, one per line, as proxy shops give them; after a proxy, separated by a space
/// or a tab, may come its country (`DE`, `Germany DE`). Lines starting with `#` are skipped.
/// Returns the exits and, for lines that could not be read, their numbers with the reason (never
/// the line itself: it may hold a password).
pub fn exits_from_list(text: &str) -> (Vec<Exit>, Vec<String>) {
    let mut exits = Vec::new();
    let mut bad = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let (addr, tag) = match line.split_once(char::is_whitespace) {
            Some((a, t)) => (a, t.trim()),
            None => (line, ""),
        };
        match (Net::Proxy { url: addr.into() }).normalized() {
            Ok(net) => {
                let label = net.view().label;
                let mut country = country_in(tag);
                if country.is_empty() {
                    // a shop's host name often says it: de.proxy-shop.net
                    country = country_in(
                        label
                            .split("://")
                            .nth(1)
                            .unwrap_or("")
                            .split(':')
                            .next()
                            .unwrap_or(""),
                    );
                }
                exits.push(Exit {
                    id: new_id(),
                    net,
                    name: label,
                    country,
                    seen: None,
                });
            }
            Err(e) => bad.push(format!("строка {}: {e}", i + 1)),
        }
    }
    (exits, bad)
}

/// Whatever was given, as a file or pasted: one or more WireGuard configs (each starts with
/// `[Interface]`), or else a list of proxies. `name`: the file's name ("" when pasted).
pub fn exits_from_text(name: &str, text: &str) -> (Vec<Exit>, Vec<String>) {
    let starts: Vec<usize> = text
        .match_indices('[')
        .map(|(i, _)| i)
        .filter(|&i| {
            (i == 0 || text[..i].ends_with('\n'))
                && text
                    .get(i..i + 11)
                    .is_some_and(|s| s.eq_ignore_ascii_case("[interface]"))
        })
        .collect();
    if starts.is_empty() {
        let (ex, bad) = exits_from_list(text);
        let bad = if name.is_empty() {
            bad
        } else {
            bad.into_iter().map(|b| format!("{name}, {b}")).collect()
        };
        return (ex, bad);
    }
    let mut exits = Vec::new();
    let mut bad = Vec::new();
    let many = starts.len() > 1;
    for (n, &a) in starts.iter().enumerate() {
        let b = starts.get(n + 1).copied().unwrap_or(text.len());
        let label = match (name.is_empty(), many) {
            (false, false) => name.to_string(),
            (false, true) => format!("{} #{}", name.trim_end_matches(".conf"), n + 1),
            (true, _) => format!("конфиг {}", n + 1),
        };
        match exit_from_conf(&label, &text[a..b]) {
            Ok(mut e) => {
                // pasted: the server's name says more than «конфиг 1»
                if name.is_empty() {
                    if let Net::Wg { conf } = &e.net {
                        if let Ok(c) = wg::parse(conf) {
                            e.name = c
                                .endpoint
                                .rsplit_once(':')
                                .map(|(h, _)| h.to_string())
                                .unwrap_or(c.endpoint);
                        }
                    }
                }
                exits.push(e)
            }
            Err(e) => bad.push(e),
        }
    }
    (exits, bad)
}

/// What ipinfo.io says about the IP a request came from.
pub fn read_seen(json: &str, now: u64) -> Option<Seen> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let ip = v.get("ip")?.as_str()?.to_string();
    let s = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string()
    };
    Some(Seen {
        ip,
        country: s("country").to_ascii_lowercase(),
        city: s("city"),
        at: now,
        error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(n: u8, country: &str) -> Exit {
        Exit {
            id: format!("e{n}"),
            net: Net::Proxy {
                url: format!("socks5://10.0.0.{n}:1080"),
            },
            name: format!("p{n}"),
            country: country.into(),
            seen: None,
        }
    }

    #[test]
    fn countries_from_names() {
        assert_eq!(country_in("de-fra.prod.surfshark.com"), "de");
        assert_eq!(country_in("se-got-wg-001"), "se");
        assert_eq!(country_in("NL-FREE#12"), "nl");
        assert_eq!(country_in("Germany DE"), "de");
        assert_eq!(country_in("uk-lon"), "gb");
        assert_eq!(country_in("nl1.vpn.example"), "nl");
        assert_eq!(country_in("185.12.40.7"), "");
        assert_eq!(country_in("wg0"), "");
        assert_eq!(country_in("home-server"), "");
    }

    #[test]
    fn proxy_lists_as_shops_give_them() {
        let (ex, bad) = exits_from_list(
            "# мои прокси\n1.2.3.4:1080:user:secret DE\nsocks5://u:p@de.shop.net:1080\n\nhttp://5.6.7.8:3128\tНидерланды NL\nnonsense line\nftp://x:1\n",
        );
        assert_eq!(ex.len(), 3);
        assert_eq!(ex[0].country, "de");
        assert_eq!(ex[0].name, "socks5://1.2.3.4:1080");
        assert_eq!(ex[1].country, "de", "from the shop's host name");
        assert_eq!(ex[2].country, "nl");
        assert_eq!(bad.len(), 2);
        assert!(bad[0].starts_with("строка 6"));
        assert!(!bad.iter().any(|b| b.contains("secret")));
        assert!(!format!(
            "{:?}",
            Pool {
                exits: ex,
                ..Default::default()
            }
            .view()
        )
        .contains("secret"));
    }

    #[test]
    fn surfshark_conf() {
        let conf = "[Interface]\nPrivateKey = 0Lk2b7WAz1s2Qd0tNpO0jY2yYwzqk9fZ8hS3m6Hq0WI=\nAddress = 10.14.0.2/16\nDNS = 162.252.172.57, 149.154.159.92\n\n[Peer]\nPublicKey = o07k/2dsaQkLLSR0dCI/FUd3FLik/F/HBBcOGUkNQGo=\nAllowedIPs = 0.0.0.0/0\nEndpoint = de-fra.prod.surfshark.com:51820\n";
        let e = exit_from_conf("Surfshark_wg.conf", conf).unwrap();
        assert_eq!(
            e.country, "de",
            "from the server name when the file name says nothing"
        );
        let e = exit_from_conf("nl-ams.conf", conf).unwrap();
        assert_eq!((e.name.as_str(), e.country.as_str()), ("nl-ams", "nl"));
        assert!(exit_from_conf("x.conf", "[Interface]\n").is_err());
    }

    #[test]
    fn no_two_accounts_share_an_exit_and_changes_keep_the_country() {
        let mut p = Pool::default();
        p.add(vec![
            px(1, "de"),
            px(2, "de"),
            px(3, "nl"),
            px(4, "de"),
            px(5, "de"),
        ]);
        assert_eq!(
            p.add(vec![px(1, "de")]),
            0,
            "the same proxy twice is one exit"
        );
        for (n, a) in ["a", "b", "c"].iter().enumerate() {
            let e = p.choose(a, "de", n as u64).unwrap();
            p.assign(a, &e, 1000);
        }
        let mut got: Vec<&str> = p.slots.values().map(|s| s.exit.as_str()).collect();
        got.sort();
        got.dedup();
        assert_eq!(got.len(), 3, "three accounts, three different exits");
        assert!(p
            .slots
            .values()
            .all(|s| p.exit(&s.exit).unwrap().country == "de"));
        // one German exit is left (e3 is Dutch): each German account can only move to it, one at a time
        let a_old = p.slots["a"].exit.clone();
        let next = p.choose("a", "", 0).unwrap();
        assert_ne!(next, a_old);
        assert_eq!(p.exit(&next).unwrap().country, "de");
        p.assign("a", &next, 2000);
        assert_eq!(p.slots["a"].used, vec![a_old.clone()]);
        // b: the only free German one is a's old one
        assert_eq!(p.choose("b", "", 0).unwrap(), a_old);
        // without «same country» the Dutch one is fine too
        p.same_country = false;
        p.exits.retain(|e| e.id != a_old);
        assert_eq!(p.choose("b", "", 0).unwrap(), "e3");
        p.same_country = true;
        assert_eq!(p.choose("b", "", 0), Err(Short::NoneInCountry));
        // nothing free at all
        let mut q = Pool::default();
        q.add(vec![px(1, "de")]);
        q.assign("a", "e1", 0);
        assert_eq!(q.choose("b", "", 0), Err(Short::NoneFree));
        assert_eq!(
            q.choose("a", "", 0),
            Err(Short::NoneFree),
            "its own is not a change"
        );
    }

    #[test]
    fn prefers_exits_not_had_lately() {
        let mut p = Pool {
            same_country: false,
            ..Default::default()
        };
        p.add(vec![px(1, ""), px(2, ""), px(3, "")]);
        p.assign("a", "e1", 0);
        p.assign("a", "e2", 1);
        // e3 never had: always e3, whatever the roll
        for roll in 0..5 {
            assert_eq!(p.choose("a", "", roll).unwrap(), "e3");
        }
        p.assign("a", "e3", 2);
        assert_eq!(
            p.choose("a", "", 7).unwrap(),
            "e1",
            "the one had longest ago"
        );
    }

    #[test]
    fn when_it_changes() {
        let mut p = Pool::default();
        p.add(vec![px(1, "")]);
        p.assign("a", "e1", 1_000_000);
        let next = p.next_change("a").unwrap();
        assert!((1_000_000 + 7 * 86400..1_000_000 + 7 * 86400 + SPREAD_SECS).contains(&next));
        assert_eq!(next, p.next_change("a").unwrap(), "stable");
        assert!(!p.due("a", next - 1) && p.due("a", next));
        p.every_days = 0;
        assert!(p.next_change("a").is_none() && !p.due("a", u64::MAX));
        assert_eq!(p.remove("e1"), vec!["a".to_string()]);
        assert!(p.net_of("a").is_none());
    }

    #[test]
    fn files_or_text_either_way() {
        let one = "[Interface]\nPrivateKey = 0Lk2b7WAz1s2Qd0tNpO0jY2yYwzqk9fZ8hS3m6Hq0WI=\nAddress = 10.14.0.2/16\n\n[Peer]\nPublicKey = o07k/2dsaQkLLSR0dCI/FUd3FLik/F/HBBcOGUkNQGo=\nEndpoint = nl-ams.prod.surfshark.com:51820\n";
        // two configs pasted one after another
        let (ex, bad) = exits_from_text("", &format!("{one}\n{}", one.replace("nl-ams", "de-fra")));
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(ex.len(), 2);
        assert_eq!(
            (ex[0].name.as_str(), ex[0].country.as_str()),
            ("nl-ams.prod.surfshark.com", "nl")
        );
        assert_eq!(ex[1].country, "de");
        // a .txt file with proxies
        let (ex, bad) = exits_from_text("proxies.txt", "1.2.3.4:1080:u:p DE\nbad\n");
        assert_eq!((ex.len(), ex[0].country.as_str()), (1, "de"));
        assert_eq!(bad, vec!["proxies.txt, строка 2: Укажите прокси как хост:порт, например socks5://1.2.3.4:1080".to_string()]);
        // a .conf file
        let (ex, _) = exits_from_text("pl-waw.conf", one);
        assert_eq!(
            (ex[0].name.as_str(), ex[0].country.as_str()),
            ("pl-waw", "pl")
        );
    }

    #[test]
    fn ipinfo() {
        let s = read_seen(
            r#"{"ip":"185.1.2.3","city":"Frankfurt am Main","country":"DE","org":"AS1"}"#,
            5,
        )
        .unwrap();
        assert_eq!(
            (s.ip.as_str(), s.country.as_str(), s.city.as_str(), s.at),
            ("185.1.2.3", "de", "Frankfurt am Main", 5)
        );
        assert!(read_seen("<html>", 0).is_none());
    }
}
