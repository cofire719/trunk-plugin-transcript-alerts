//! Looking for words in a transcript, and not alerting twice for the same thing.
//! Standard library only, so it can be tested anywhere.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Lower case, letters and digits only, one space between words: "Working fire!" and
/// "working  FIRE" both become "working fire", and "10-50" becomes "10 50".
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            out.extend(ch.to_lowercase());
            gap = false;
        } else if !gap {
            out.push(' ');
            gap = true;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// One word or phrase to look for. A trailing `*` matches any ending: `evacuat*` finds
/// evacuate, evacuating and evacuation. Without it, whole words only: `fire` does not
/// find `firearm`.
#[derive(Debug, Clone, PartialEq)]
struct Phrase {
    text: String,
    prefix: bool,
}

impl Phrase {
    fn parse(raw: &str) -> Option<Phrase> {
        let raw = raw.trim();
        let prefix = raw.ends_with('*');
        let text = normalize(raw);
        (!text.is_empty()).then_some(Phrase { text, prefix })
    }

    fn found_in(&self, padded: &str) -> bool {
        // `padded` is the transcript with a space on both ends, so a phrase can only match
        // whole words at its start; at its end too unless it is a prefix.
        let needle = if self.prefix {
            format!(" {}", self.text)
        } else {
            format!(" {} ", self.text)
        };
        padded.contains(&needle)
    }
}

/// What to look for, and what makes a transcript not count.
#[derive(Debug, Clone, Default)]
pub struct Words {
    look_for: Vec<Phrase>,
    ignore: Vec<Phrase>,
}

impl Words {
    pub fn new(look_for: &[String], ignore: &[String]) -> Words {
        Words {
            look_for: look_for.iter().filter_map(|w| Phrase::parse(w)).collect(),
            ignore: ignore.iter().filter_map(|w| Phrase::parse(w)).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.look_for.is_empty()
    }

    /// The phrases found in `text`, as written in the settings (normalized), or None when
    /// nothing was found or an ignore phrase is there.
    pub fn check(&self, text: &str) -> Option<Vec<String>> {
        let padded = format!(" {} ", normalize(text));
        if self.ignore.iter().any(|p| p.found_in(&padded)) {
            return None;
        }
        let found: Vec<String> = self
            .look_for
            .iter()
            .filter(|p| p.found_in(&padded))
            .map(|p| p.text.clone())
            .collect();
        (!found.is_empty()).then_some(found)
    }
}

/// One alert per rule and talkgroup in a window, so a call repeated three times is one push.
pub struct Cooldown {
    window: Duration,
    last: HashMap<(usize, u32), Instant>,
}

impl Cooldown {
    pub fn new(window: Duration) -> Cooldown {
        Cooldown {
            window,
            last: HashMap::new(),
        }
    }

    /// True (and remembers it) if this rule may alert for this talkgroup now.
    pub fn allow(&mut self, rule: usize, talkgroup: u32, now: Instant) -> bool {
        if self.last.len() > 2000 {
            let window = self.window;
            self.last
                .retain(|_, t| now.saturating_duration_since(*t) < window);
        }
        match self.last.get(&(rule, talkgroup)) {
            Some(t) if now.saturating_duration_since(*t) < self.window => false,
            _ => {
                self.last.insert((rule, talkgroup), now);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(look: &[&str], ignore: &[&str]) -> Words {
        let l: Vec<String> = look.iter().map(|s| s.to_string()).collect();
        let i: Vec<String> = ignore.iter().map(|s| s.to_string()).collect();
        Words::new(&l, &i)
    }

    #[test]
    fn normalize_keeps_words_only() {
        assert_eq!(normalize("  Working  FIRE!! "), "working fire");
        assert_eq!(normalize("10-50, MVA"), "10 50 mva");
        assert_eq!(normalize("960 East Saxony Drive."), "960 east saxony drive");
        assert_eq!(normalize("...?!"), "");
    }

    #[test]
    fn finds_phrases_ignoring_case_and_punctuation() {
        let w = words(&["chest pain", "structure fire"], &[]);
        let hit = w.check("Pueblo West fire, at 960 East Saxony Drive, front lobby, Chest Pain, cross streets").unwrap();
        assert_eq!(hit, vec!["chest pain".to_string()]);
        assert!(w.check("625 in route").is_none());
    }

    #[test]
    fn whole_words_only_unless_star() {
        let w = words(&["fire"], &[]);
        assert!(w.check("a firearm was seen").is_none());
        assert!(w.check("fire.").is_some());
        let w = words(&["evacuat*"], &[]);
        assert!(w.check("start evacuating the block").is_some());
        assert!(w.check("evacuation ordered").is_some());
        assert!(w.check("they vacated").is_none());
    }

    #[test]
    fn several_hits_are_all_listed() {
        let w = words(&["working fire", "entrapment", "mayday"], &[]);
        let hit = w
            .check("Mayday mayday, working fire, possible entrapment")
            .unwrap();
        assert_eq!(hit.len(), 3);
    }

    #[test]
    fn ignore_phrases_cancel_the_alert() {
        let w = words(&["structure fire"], &["drill", "training"]);
        assert!(w.check("structure fire at the academy").is_some());
        assert!(w.check("this is a drill, structure fire").is_none());
    }

    #[test]
    fn blank_entries_are_dropped() {
        let w = words(&["", "  ", "*"], &[""]);
        assert!(w.is_empty());
        assert!(w.check("anything").is_none());
    }

    #[test]
    fn cooldown_is_per_rule_and_talkgroup() {
        let mut c = Cooldown::new(Duration::from_secs(120));
        let t0 = Instant::now();
        assert!(c.allow(0, 4364, t0));
        assert!(!c.allow(0, 4364, t0 + Duration::from_secs(30)));
        assert!(c.allow(0, 4294, t0 + Duration::from_secs(30)));
        assert!(c.allow(1, 4364, t0 + Duration::from_secs(30)));
        assert!(c.allow(0, 4364, t0 + Duration::from_secs(121)));
    }

    #[test]
    fn zero_cooldown_always_allows() {
        let mut c = Cooldown::new(Duration::ZERO);
        let t0 = Instant::now();
        assert!(c.allow(0, 1, t0));
        assert!(c.allow(0, 1, t0));
    }
}
