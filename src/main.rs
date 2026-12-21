//! Transcript alerts: watches the transcripts other plugins make and sends a push message
//! (ntfy, Discord, Slack or any webhook) when chosen words or phrases are said.
//!
//! Light on purpose: no web code of its own. Each alert is one `curl` run, from a single
//! worker thread, and the word check is a plain text search.

mod matcher;
mod send;

use matcher::{Cooldown, Words};
use schemars::JsonSchema;
use send::{Alert, Dest, Kind, Sender};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use trunk_recorder_plugin::filter::Talkgroups;
use trunk_recorder_plugin::protocol::Action;
use trunk_recorder_plugin::{
    Host, Manifest, Plugin, Product, ProductData, Reply, Setup, State, TalkgroupFilter, Topic,
};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
struct Config {
    /// Alert rules
    ///
    /// Each rule has its own words, talkgroups and place to send the alert. A transcript has to come from a transcribing plugin (such as Transcribe) first.
    rules: Vec<Rule>,
    /// Quiet time (seconds)
    ///
    /// After an alert, the same rule stays quiet for this long on the same talkgroup, so a call that is repeated is one alert. 0 turns it off.
    #[schemars(range(min = 0, max = 3600))]
    quiet_seconds: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            rules: Vec::new(),
            quiet_seconds: 120,
        }
    }
}

/// Where an alert goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Service {
    /// ntfy (phone push)
    #[default]
    Ntfy,
    /// Discord webhook
    Discord,
    /// Slack webhook
    Slack,
    /// Other webhook (JSON)
    Json,
}

impl Service {
    fn kind(self) -> Kind {
        match self {
            Service::Ntfy => Kind::Ntfy,
            Service::Discord => Kind::Discord,
            Service::Slack => Kind::Slack,
            Service::Json => Kind::Json,
        }
    }
}

/// Rule
///
/// Words to listen for, where, and where to send the alert.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
#[schemars(extend("x-actions" = [{"id": "test", "label": "Send test alert", "hint": "Sends one test message to this rule's address, so you can see it arrive."}]))]
struct Rule {
    /// Name
    ///
    /// Shown in the log, and in the alert.
    name: String,
    /// Enabled
    enabled: bool,
    /// Words to listen for
    ///
    /// Any one of them is enough. Whole words, in any case: "structure fire", "chest pain", "mayday". End with * to match any ending: "evacuat*".
    words: Vec<String>,
    /// Ignore when these are said
    ///
    /// A transcript with any of these gets no alert, such as "drill" or "training".
    ignore: Vec<String>,
    #[serde(flatten)]
    talkgroups: Talkgroups,
    /// Send to
    service: Service,
    /// Address
    ///
    /// ntfy: the full topic address, such as https://ntfy.sh/your-long-random-topic. Discord, Slack or webhook: the webhook address. Anyone with it can send you messages, so keep it private.
    #[schemars(extend("x-secret" = true))]
    url: String,
    /// ntfy access token
    ///
    /// Only if your ntfy topic needs a sign-in. Leave empty for a plain topic.
    #[schemars(extend("x-secret" = true))]
    token: String,
    /// ntfy priority
    ///
    /// min, low, default, high or urgent. High makes the phone sound.
    priority: String,
    /// Discord role to ping
    ///
    /// Only for Discord. The role's ID, numbers only, to ping on each alert; leave empty for no ping. In Discord: turn on Developer Mode (User Settings, Advanced), then Server Settings, Roles, right-click the role, Copy Role ID. Only that role is pinged, never @everyone or @here.
    role_id: String,
    /// Webhook header name
    ///
    /// Only for Other webhook (JSON). A header to send with each alert, for a webhook that needs a key: such as X-Api-Key, or Authorization. Letters, digits and dashes only. Leave empty for none.
    header_name: String,
    /// Webhook header value
    ///
    /// Only for Other webhook (JSON). The header's value, such as the API key (for Authorization, "Bearer " and the token). Kept secret, like the address.
    #[schemars(extend("x-secret" = true))]
    header_value: String,
    /// Webhook body template
    ///
    /// Only for Other webhook (JSON), optional. JSON to send in place of the standard body, with these filled in: {title}, {message}, {transcript}, {matched}, {rule}, {system}, {talkgroup}, {talkgroup_tag}, {time}, {transmission_id}. Put quotes around text ones, such as {"text": "{transcript}", "tg": {talkgroup}}. Leave empty for the standard body.
    #[schemars(extend("x-multiline" = true))]
    body_template: String,
}

impl Default for Rule {
    fn default() -> Self {
        Rule {
            name: "Alert".into(),
            enabled: true,
            words: Vec::new(),
            ignore: Vec::new(),
            talkgroups: Talkgroups::default(),
            service: Service::Ntfy,
            url: String::new(),
            token: String::new(),
            priority: "high".into(),
            role_id: String::new(),
            header_name: String::new(),
            header_value: String::new(),
            body_template: String::new(),
        }
    }
}

impl Rule {
    fn dest(&self) -> Result<Dest, String> {
        let url = self.url.trim().to_string();
        if url.is_empty() {
            return Err(format!("{}: set the address to send alerts to", self.name));
        }
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(format!(
                "{}: the address must start with https:// (or http://)",
                self.name
            ));
        }
        let kind = self.service.kind();
        let dest = Dest {
            kind,
            url,
            token: self.token.trim().to_string(),
            priority: self.priority.trim().to_string(),
            // Only Discord uses it; a leftover ID on another service is left alone.
            role: if kind == Kind::Discord {
                self.role_id.trim().to_string()
            } else {
                String::new()
            },
            // Only the JSON webhook uses these, like the role above.
            header_name: if kind == Kind::Json {
                self.header_name.trim().to_string()
            } else {
                String::new()
            },
            header_value: if kind == Kind::Json {
                self.header_value.trim().to_string()
            } else {
                String::new()
            },
            template: if kind == Kind::Json {
                self.body_template.trim().to_string()
            } else {
                String::new()
            },
        };
        dest.check().map_err(|e| format!("{}: {e}", self.name))?;
        if !dest.template.is_empty() {
            // check() has filled it in once already, so only the JSON is left to see.
            let filled = send::fill(&dest.template, &send::sample_alert())?;
            serde_json::from_str::<serde_json::Value>(&filled).map_err(|e| {
                format!(
                    "{}: the body template isn't valid JSON once filled in ({e}); \
                     put quotes around text placeholders, such as \"{{transcript}}\"",
                    self.name
                )
            })?;
        }
        Ok(dest)
    }
}

#[derive(Default)]
struct Stats {
    checked: AtomicU64,
    matched: AtomicU64,
    quieted: AtomicU64,
    sent: AtomicU64,
    failed: AtomicU64,
    dropped: AtomicU64,
}

struct Live {
    name: String,
    words: Words,
    filter: TalkgroupFilter,
    dest: Dest,
}

struct Alerts {
    host: Host,
    rules: Vec<Live>,
    cooldown: Cooldown,
    sender: Sender,
    stats: Arc<Stats>,
    last_status: Instant,
}

impl Plugin for Alerts {
    type Config = Config;
    type SystemConfig = trunk_recorder_plugin::NoConfig;

    fn manifest() -> Manifest {
        Manifest {
            name: "Transcript alerts".into(),
            subscribe: vec![Topic::Product(Some("transcript".into()))],
            ..trunk_recorder_plugin::manifest!()
        }
    }

    fn start(
        host: Host,
        setup: Setup<Config, trunk_recorder_plugin::NoConfig>,
    ) -> Result<Self, String> {
        let mut rules = Vec::new();
        for r in setup.config.rules.iter().filter(|r| r.enabled) {
            let words = Words::new(&r.words, &r.ignore);
            if words.is_empty() {
                return Err(format!(
                    "{}: add at least one word or phrase to listen for (or turn the rule off)",
                    r.name
                ));
            }
            let dest = r.dest()?;
            let filter = r.talkgroups.filter_for(&r.name)?;
            host.info(format!(
                "{}: {} -> {} ({})",
                r.name,
                if filter.is_empty() {
                    "every talkgroup".to_string()
                } else {
                    filter.describe()
                },
                send::host_of(&dest.url),
                r.words
                    .iter()
                    .filter(|w| !w.trim().is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            rules.push(Live {
                name: r.name.clone(),
                words,
                filter,
                dest,
            });
        }
        if rules.is_empty() {
            return Err("add an alert rule (or turn one on) in this plugin's settings".into());
        }
        send::check_curl()?;
        let stats = Arc::new(Stats::default());
        let sender = {
            let (host, stats) = (host.clone(), stats.clone());
            Sender::new(Arc::new(move |a, r| match r {
                Ok(()) => {
                    stats.sent.fetch_add(1, Ordering::Relaxed);
                    host.info(format!("alert sent: {} / {}", a.rule, a.title));
                }
                Err(e) => {
                    stats.failed.fetch_add(1, Ordering::Relaxed);
                    host.warn(format!("alert for {} not sent: {e}", a.rule));
                    host.status(
                        State::Warning,
                        format!("the last alert ({}) was not sent: {e}", a.rule),
                    );
                }
            }))
        };
        host.status(
            State::Ok,
            format!(
                "watching transcripts with {} rule{}",
                rules.len(),
                if rules.len() == 1 { "" } else { "s" }
            ),
        );
        Ok(Alerts {
            host,
            rules,
            cooldown: Cooldown::new(Duration::from_secs(u64::from(setup.config.quiet_seconds))),
            sender,
            stats,
            last_status: Instant::now(),
        })
    }

    fn product(&mut self, product: Product) {
        let ProductData::Transcript(t) = &product.data else {
            return;
        };
        let Some(call) = &product.call else { return };
        let text = t.text.trim();
        if text.is_empty() {
            return;
        }
        self.stats.checked.fetch_add(1, Ordering::Relaxed);
        let now = Instant::now();
        for (i, rule) in self.rules.iter().enumerate() {
            if !rule.filter.passes(call.talkgroup) {
                continue;
            }
            let Some(found) = rule.words.check(text) else {
                continue;
            };
            self.stats.matched.fetch_add(1, Ordering::Relaxed);
            if !self.cooldown.allow(i, call.talkgroup, now) {
                self.stats.quieted.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let title = if call.talkgroup_tag.trim().is_empty() {
                format!("{}: talkgroup {}", call.short_name, call.talkgroup)
            } else {
                format!("{} ({})", call.talkgroup_tag.trim(), call.talkgroup)
            };
            let alert = Alert {
                title,
                body: format!("{text}\n\nmatched: {} - {}", found.join(", "), rule.name),
                rule: rule.name.clone(),
                system: call.short_name.clone(),
                talkgroup: call.talkgroup,
                time: product.time as i64,
                transmission_id: product.transmission_id.clone(),
                transcript: text.to_string(),
                matched: found.join(", "),
                talkgroup_tag: call.talkgroup_tag.trim().to_string(),
            };
            if !self.sender.queue(rule.dest.clone(), alert) {
                self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                self.host.warn(format!(
                    "{}: too many alerts waiting to be sent; this one was dropped",
                    rule.name
                ));
            }
        }
        if self.last_status.elapsed() >= Duration::from_secs(10) {
            self.last_status = Instant::now();
            let s = &self.stats;
            self.host.status(
                State::Ok,
                format!(
                    "{} transcripts checked; {} matched, {} sent, {} failed, {} held back by quiet time",
                    s.checked.load(Ordering::Relaxed),
                    s.matched.load(Ordering::Relaxed),
                    s.sent.load(Ordering::Relaxed),
                    s.failed.load(Ordering::Relaxed),
                    s.quieted.load(Ordering::Relaxed)
                ),
            );
        }
    }

    fn action(&mut self, a: Action, reply: Reply) {
        if a.action != "test" {
            reply.fail("This plugin has no such action");
            return;
        }
        let rule: Rule = match serde_json::from_value(a.value) {
            Ok(r) => r,
            Err(e) => return reply.fail(format!("Couldn't read the rule's settings: {e}")),
        };
        let dest = match rule.dest() {
            Ok(d) => d,
            Err(e) => return reply.fail(e),
        };
        thread::spawn(move || {
            let text = "This is a test from Transcript alerts. If you can read this, the rule can reach you.";
            let alert = Alert {
                title: format!("Test alert: {}", rule.name),
                body: text.into(),
                transcript: text.into(),
                matched: String::new(),
                talkgroup_tag: String::new(),
                rule: rule.name.clone(),
                system: String::new(),
                talkgroup: 0,
                time: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64),
                transmission_id: String::new(),
            };
            match send::send(&dest, &alert) {
                Ok(()) => reply.ok(format!(
                    "Sent to {}. Check that it arrived.",
                    send::host_of(&dest.url)
                )),
                Err(e) => reply.fail(e),
            }
        });
    }
}

fn main() {
    trunk_recorder_plugin::run::<Alerts>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webhook(template: &str) -> Rule {
        Rule {
            service: Service::Json,
            url: "https://x.test/h".into(),
            body_template: template.into(),
            ..Rule::default()
        }
    }

    #[test]
    fn body_template_must_be_json_once_filled_in() {
        assert!(webhook("").dest().is_ok());
        let ok = webhook("{\"text\": \"{transcript}\",\n \"tg\": {talkgroup}, \"t\": {time}}");
        assert_eq!(ok.dest().unwrap().template, ok.body_template);
        for bad in [
            r#"{"text": {transcript}}"#,
            r#"{"id": {transmission_id}}"#,
            r#"{"text": "{transcript}""#,
            "not json",
        ] {
            let e = webhook(bad).dest().unwrap_err();
            assert!(e.contains("isn't valid JSON"), "{bad}: {e}");
        }
        let e = webhook(r#"{"text": "{transcrpt}"}"#).dest().unwrap_err();
        assert!(e.contains("unknown placeholder"), "{e}");
    }

    #[test]
    fn body_template_is_only_for_the_json_webhook() {
        let mut r = webhook("not json");
        r.service = Service::Ntfy;
        assert!(r.dest().unwrap().template.is_empty());
    }
}
