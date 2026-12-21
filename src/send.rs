//! Sending an alert by running `curl`, so the plugin needs no web or TLS code of its own.
//! The address and token go to curl on its standard input, never on its command line,
//! so they don't show up in `ps`. Standard library only.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Ntfy,
    Discord,
    Slack,
    /// A plain JSON object, for anything else that takes a webhook.
    Json,
}

#[derive(Debug, Clone)]
pub struct Dest {
    pub kind: Kind,
    pub url: String,
    /// ntfy access token, if the topic needs one.
    pub token: String,
    /// ntfy: min, low, default, high or urgent.
    pub priority: String,
    /// Discord: the ID of a role to ping, digits only. Empty for no ping. Ignored by the others.
    pub role: String,
    /// Webhook (JSON): a header to send with each alert, such as `X-Api-Key`. Empty for none.
    /// Ignored by the others.
    pub header_name: String,
    /// Its value, such as an API key: a secret, like the address.
    pub header_value: String,
    /// Webhook (JSON): the body to send in place of the standard one, with placeholders
    /// (see [`fill`]). Empty for the standard body. Ignored by the others.
    pub template: String,
}

/// A Discord role ID is a number (up to 20 digits). Nothing else may get into the message,
/// so a typo can't turn into `@everyone` or break the JSON.
pub fn valid_role_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit())
}

/// A header name: letters, digits and dashes only, so it can't end the line or add another
/// header.
pub fn valid_header_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl Dest {
    /// Settings that can be wrong before anything is sent.
    pub fn check(&self) -> Result<(), String> {
        if self.kind == Kind::Discord && !self.role.is_empty() && !valid_role_id(&self.role) {
            return Err(
                "the role ID must be numbers only (in Discord: Server Settings, \
                 Roles, right-click the role, Copy Role ID)"
                    .to_string(),
            );
        }
        if self.kind == Kind::Json {
            if !self.header_name.is_empty() && !valid_header_name(&self.header_name) {
                return Err(
                    "the header name must be letters, digits and dashes only, such as X-Api-Key"
                        .to_string(),
                );
            }
            if self.header_name.is_empty() != self.header_value.is_empty() {
                return Err("set both the header name and its value, or neither".to_string());
            }
            if !self.template.is_empty() {
                fill(&self.template, &sample_alert())?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Alert {
    pub title: String,
    pub body: String,
    pub rule: String,
    pub system: String,
    pub talkgroup: u32,
    /// Unix seconds: when the transcript was made.
    pub time: i64,
    /// The call's id on this recorder (unique per call). Empty for a test alert.
    pub transmission_id: String,
    /// The transcript alone, and the words it matched (comma separated), for a body template.
    pub transcript: String,
    pub matched: String,
    /// The talkgroup's name, when known.
    pub talkgroup_tag: String,
}

/// The names a body template can use, each in braces: `{transcript}`.
pub const PLACEHOLDERS: [&str; 10] = [
    "title",
    "message",
    "transcript",
    "matched",
    "rule",
    "system",
    "talkgroup",
    "talkgroup_tag",
    "time",
    "transmission_id",
];

fn value_of(name: &str, a: &Alert) -> Option<String> {
    Some(match name {
        "title" => a.title.clone(),
        "message" => cut(&a.body, 3000),
        "transcript" => cut(&a.transcript, 3000),
        "matched" => a.matched.clone(),
        "rule" => a.rule.clone(),
        "system" => a.system.clone(),
        "talkgroup" => a.talkgroup.to_string(),
        "talkgroup_tag" => a.talkgroup_tag.clone(),
        "time" => a.time.to_string(),
        "transmission_id" => a.transmission_id.clone(),
        _ => return None,
    })
}

/// A body template with each `{name}` filled in from the alert. Every value is JSON-escaped,
/// so text can't break out of the quotes the template puts around it (`"{transcript}"`);
/// `{talkgroup}` and `{time}` are numbers and can go without quotes. A `{` that isn't a name
/// and `}` is left as it is, so the template's own JSON braces are fine. An unknown name is
/// an error, so a typo is caught before anything is sent.
pub fn fill(template: &str, a: &Alert) -> Result<String, String> {
    let mut out = String::with_capacity(template.len() + a.body.len());
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let n = after
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || *b == b'_')
            .count();
        if n > 0 && after[n..].starts_with('}') {
            let name = &after[..n];
            let value = value_of(name, a).ok_or_else(|| {
                format!(
                    "the body template has an unknown placeholder {{{name}}}; it can use {}",
                    PLACEHOLDERS.map(|p| format!("{{{p}}}")).join(", ")
                )
            })?;
            out.push_str(&json_escape(&value));
            rest = &after[n + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// An alert with every field filled in, to try a body template on before anything is sent.
/// Its text values are not numbers, so a text placeholder left without quotes shows up as
/// JSON that doesn't parse.
pub fn sample_alert() -> Alert {
    Alert {
        title: "Fire Dispatch (1001)".into(),
        body: "Engine 4, \"working fire\" at 12 Main Street\n\nmatched: working fire - Fire".into(),
        rule: "Fire".into(),
        system: "county".into(),
        talkgroup: 1001,
        time: 1_766_300_000,
        transmission_id: "1001-1766299990".into(),
        transcript: "Engine 4, \"working fire\" at 12 Main Street".into(),
        matched: "working fire".into(),
        talkgroup_tag: "Fire Dispatch".into(),
    }
}

/// Escape for a JSON string (the part between the quotes).
pub fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

/// Escape for a double-quoted value in a curl config file.
pub fn cfg_quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => o.push(c),
        }
    }
    o
}

/// A header value: printable ASCII only, one line. ntfy would otherwise reject names with accents.
pub fn header_safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() {
                c
            } else if c.is_ascii_control() {
                ' '
            } else {
                '?'
            }
        })
        .collect()
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

/// A Discord message: its text (at most 1900 characters, a role ping included) and the
/// `allowed_mentions` part of the JSON, which is empty when no role is pinged.
///
/// With a role, `allowed_mentions` names exactly that role and `parse` is empty, so nothing in
/// the transcript text, `@everyone` and `@here` included, can ping anyone else.
fn discord_message(d: &Dest, a: &Alert) -> (String, String) {
    let ping = if valid_role_id(&d.role) {
        format!("<@&{}> ", d.role)
    } else {
        String::new()
    };
    let text = format!("{ping}**{}**\n{}", a.title, cut(&a.body, 1500));
    let mentions = if ping.is_empty() {
        String::new()
    } else {
        format!(
            ",\"allowed_mentions\":{{\"parse\":[],\"roles\":[\"{}\"]}}",
            json_escape(&d.role)
        )
    };
    (cut(&text, 1900), mentions)
}

/// What goes to curl on standard input: its config file (`curl -K -`).
pub fn curl_config(d: &Dest, a: &Alert) -> String {
    let mut c = String::new();
    c.push_str(&format!("url = \"{}\"\n", cfg_quote(&d.url)));
    c.push_str("request = \"POST\"\n");
    match d.kind {
        Kind::Ntfy => {
            c.push_str("header = \"Content-Type: text/plain; charset=utf-8\"\n");
            c.push_str(&format!(
                "header = \"Title: {}\"\n",
                cfg_quote(&header_safe(&a.title))
            ));
            let p = header_safe(d.priority.trim());
            c.push_str(&format!(
                "header = \"Priority: {}\"\n",
                if p.is_empty() {
                    "high".to_string()
                } else {
                    cfg_quote(&p)
                }
            ));
            c.push_str("header = \"Tags: rotating_light\"\n");
            if !d.token.trim().is_empty() {
                c.push_str(&format!(
                    "header = \"Authorization: Bearer {}\"\n",
                    cfg_quote(&header_safe(d.token.trim()))
                ));
            }
            c.push_str(&format!(
                "data-binary = \"{}\"\n",
                cfg_quote(&cut(&a.body, 3000))
            ));
        }
        Kind::Discord => {
            c.push_str("header = \"Content-Type: application/json\"\n");
            let (text, mentions) = discord_message(d, a);
            c.push_str(&format!(
                "data-binary = \"{}\"\n",
                cfg_quote(&format!(
                    "{{\"content\":\"{}\"{mentions}}}",
                    json_escape(&text)
                ))
            ));
        }
        Kind::Slack => {
            c.push_str("header = \"Content-Type: application/json\"\n");
            let text = format!("*{}*\n{}", a.title, cut(&a.body, 3000));
            c.push_str(&format!(
                "data-binary = \"{}\"\n",
                cfg_quote(&format!("{{\"text\":\"{}\"}}", json_escape(&text)))
            ));
        }
        Kind::Json => {
            c.push_str("header = \"Content-Type: application/json\"\n");
            if valid_header_name(&d.header_name) {
                c.push_str(&format!(
                    "header = \"{}: {}\"\n",
                    d.header_name,
                    cfg_quote(&header_safe(&d.header_value))
                ));
            }
            let j = if !d.template.is_empty() {
                // check() has already refused a template with an unknown name.
                fill(&d.template, a).unwrap_or_default()
            } else {
                format!(
                    "{{\"title\":\"{}\",\"message\":\"{}\",\"rule\":\"{}\",\"system\":\"{}\",\"talkgroup\":{},\"time\":{},\"transmission_id\":\"{}\"}}",
                    json_escape(&a.title),
                    json_escape(&cut(&a.body, 3000)),
                    json_escape(&a.rule),
                    json_escape(&a.system),
                    a.talkgroup,
                    a.time,
                    json_escape(&a.transmission_id)
                )
            };
            c.push_str(&format!("data-binary = \"{}\"\n", cfg_quote(&j)));
        }
    }
    c
}

/// Only http and https, so a mistyped address can never read a file or reach another protocol.
const CURL_ARGS: [&str; 10] = [
    "-sS",
    "--fail",
    "--proto",
    "=http,https",
    "-m",
    "15",
    "--retry",
    "2",
    "-K",
    "-",
];

pub fn check_curl() -> Result<(), String> {
    Command::new("curl")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|_| ())
        .map_err(|_| "curl isn't installed (sudo apt install curl)".to_string())
}

/// Send one alert. Blocks until curl is done (at most about 45 s with its retries).
pub fn send(d: &Dest, a: &Alert) -> Result<(), String> {
    d.check()?;
    let mut child = Command::new("curl")
        .args(CURL_ARGS)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(curl_config(d, a).as_bytes())
            .map_err(|e| format!("curl: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr)
            .lines()
            .next()
            .unwrap_or("failed")
            .trim()
            .to_string();
        Err(redact(&msg, &d.url))
    }
}

/// Where an address leads, without the secret part: `https://ntfy.sh/…`.
pub fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split('/').next().unwrap_or("");
    format!(
        "{}://{}/…",
        url.split("://")
            .next()
            .filter(|_| url.contains("://"))
            .unwrap_or("https"),
        host
    )
}

fn redact(msg: &str, url: &str) -> String {
    if url.is_empty() {
        msg.to_string()
    } else {
        msg.replace(url, &host_of(url))
    }
}

/// A small queue and one worker, so a slow server never holds up the recorder's events.
pub type Done = Arc<dyn Fn(&Alert, Result<(), String>) + Send + Sync>;

pub struct Sender {
    tx: Option<SyncSender<(Dest, Alert)>>,
    worker: Option<JoinHandle<()>>,
}

impl Sender {
    /// `done` is told how each alert went: Ok, or why not.
    pub fn new(done: Done) -> Sender {
        let (tx, rx) = sync_channel::<(Dest, Alert)>(16);
        let worker = thread::spawn(move || {
            while let Ok((d, a)) = rx.recv() {
                let r = send(&d, &a);
                done(&a, r);
            }
        });
        Sender {
            tx: Some(tx),
            worker: Some(worker),
        }
    }

    /// False if 16 alerts are already waiting (the server is down or very slow).
    pub fn queue(&self, d: Dest, a: Alert) -> bool {
        self.tx
            .as_ref()
            .is_some_and(|tx| tx.try_send((d, a)).is_ok())
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    fn alert() -> Alert {
        Alert {
            title: "Pueblo West FD Disp (4364)".into(),
            body: "Pueblo West fire, at 960 East Saxony Drive, \"chest pain\"\nmatched: chest pain"
                .into(),
            rule: "Medical".into(),
            system: "pubdtrs".into(),
            talkgroup: 4364,
            time: 1_766_300_000,
            transmission_id: "4364-1766299990".into(),
            transcript: "Pueblo West fire, at 960 East Saxony Drive, \"chest pain\"".into(),
            matched: "chest pain".into(),
            talkgroup_tag: "Pueblo West FD Disp".into(),
        }
    }

    fn dest(kind: Kind, url: &str) -> Dest {
        Dest {
            kind,
            url: url.into(),
            token: String::new(),
            priority: String::new(),
            role: String::new(),
            header_name: String::new(),
            header_value: String::new(),
            template: String::new(),
        }
    }

    fn json_with_template(url: &str, template: &str) -> Dest {
        let mut d = dest(Kind::Json, url);
        d.template = template.into();
        d
    }

    fn json_with_header(url: &str, name: &str, value: &str) -> Dest {
        let mut d = dest(Kind::Json, url);
        d.header_name = name.into();
        d.header_value = value.into();
        d
    }

    const ROLE: &str = "123456789012345678";

    fn discord_with_role(url: &str, role: &str) -> Dest {
        let mut d = dest(Kind::Discord, url);
        d.role = role.into();
        d
    }

    #[test]
    fn escapes() {
        assert_eq!(
            json_escape("a\"b\\c\nd\te\u{1}"),
            "a\\\"b\\\\c\\nd\\te\\u0001"
        );
        assert_eq!(cfg_quote("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
        assert_eq!(header_safe("Café\nTG"), "Caf? TG");
    }

    #[test]
    fn ntfy_config_has_headers_and_body() {
        let mut d = dest(Kind::Ntfy, "https://ntfy.sh/secret-topic");
        d.token = "tk_abc".into();
        d.priority = "urgent".into();
        let c = curl_config(&d, &alert());
        assert!(c.contains("url = \"https://ntfy.sh/secret-topic\""));
        assert!(c.contains("header = \"Title: Pueblo West FD Disp (4364)\""));
        assert!(c.contains("header = \"Priority: urgent\""));
        assert!(c.contains("header = \"Authorization: Bearer tk_abc\""));
        assert!(c.contains("data-binary = \"Pueblo West fire, at 960 East Saxony Drive, \\\"chest pain\\\"\\nmatched: chest pain\""));
        let none = curl_config(&dest(Kind::Ntfy, "https://ntfy.sh/x"), &alert());
        assert!(none.contains("Priority: high") && !none.contains("Authorization"));
    }

    #[test]
    fn webhook_bodies_are_valid_json_shapes() {
        let d = curl_config(
            &dest(Kind::Discord, "https://discord.com/api/webhooks/1/x"),
            &alert(),
        );
        assert!(d.contains("application/json"));
        assert!(
            d.contains("{\\\"content\\\":\\\"**Pueblo West FD Disp (4364)**\\\\n"),
            "{d}"
        );
        let s = curl_config(
            &dest(Kind::Slack, "https://hooks.slack.com/services/x"),
            &alert(),
        );
        assert!(
            s.contains("{\\\"text\\\":\\\"*Pueblo West FD Disp (4364)*"),
            "{s}"
        );
        let j = curl_config(&dest(Kind::Json, "https://example.test/hook"), &alert());
        assert!(
            j.contains("\\\"talkgroup\\\":4364,\\\"time\\\":1766300000,\\\"transmission_id\\\":\\\"4364-1766299990\\\"}"),
            "{j}"
        );
        assert!(j.contains("\\\"rule\\\":\\\"Medical\\\""), "{j}");
    }

    #[test]
    fn discord_without_a_role_is_unchanged() {
        let c = curl_config(&dest(Kind::Discord, "https://d.test/h"), &alert());
        assert!(!c.contains("<@&"), "{c}");
        assert!(!c.contains("allowed_mentions"), "{c}");
        assert!(
            c.contains("{\\\"content\\\":\\\"**Pueblo West FD Disp (4364)**\\\\n"),
            "{c}"
        );
    }

    #[test]
    fn discord_role_is_pinged_and_only_that_role() {
        let c = curl_config(&discord_with_role("https://d.test/h", ROLE), &alert());
        assert!(
            c.contains(
                "{\\\"content\\\":\\\"<@&123456789012345678> **Pueblo West FD Disp (4364)**\\\\n"
            ),
            "{c}"
        );
        assert!(
            c.contains(
                "\\\"allowed_mentions\\\":{\\\"parse\\\":[],\\\"roles\\\":[\\\"123456789012345678\\\"]}}"
            ),
            "{c}"
        );
        assert!(!c.contains("@everyone") && !c.contains("@here"), "{c}");
    }

    #[test]
    fn role_is_only_used_for_discord() {
        for kind in [Kind::Ntfy, Kind::Slack, Kind::Json] {
            let mut d = dest(kind, "https://x.test/h");
            d.role = ROLE.into();
            let c = curl_config(&d, &alert());
            assert!(!c.contains("<@&") && !c.contains("allowed_mentions"), "{c}");
            // Even a bad ID is not an error for them: the setting is not used.
            d.role = "everyone".into();
            assert!(d.check().is_ok());
        }
    }

    #[test]
    fn role_id_must_be_digits_only() {
        assert!(valid_role_id("123456789012345678"));
        assert!(valid_role_id("1"));
        for bad in [
            "",
            " ",
            "12a",
            "everyone",
            "@everyone",
            "<@&123456789012345678>",
            "123 456",
            " 123",
            "123\n",
            "12\"3",
            "１２３",
            "123456789012345678901",
        ] {
            assert!(!valid_role_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_bad_role_is_rejected_and_never_reaches_the_message() {
        let d = discord_with_role("https://d.test/h", "everyone");
        let e = d.check().unwrap_err();
        assert!(e.contains("numbers only"), "{e}");
        assert!(!e.contains("everyone"), "the value is not repeated: {e}");
        // send() stops before running curl.
        let e = send(&d, &alert()).unwrap_err();
        assert!(e.contains("numbers only"), "{e}");
        // And even if it got as far as the JSON, it would not be in it.
        let c = curl_config(&d, &alert());
        assert!(!c.contains("<@&") && !c.contains("allowed_mentions"), "{c}");
        assert!(!c.contains("everyone"), "{c}");
        // Empty means no ping, and is fine.
        assert!(discord_with_role("https://d.test/h", "").check().is_ok());
    }

    #[test]
    fn the_ping_counts_toward_the_1900_character_cut() {
        let mut a = alert();
        a.body = "x".repeat(10_000);
        let (with, _) = discord_message(&discord_with_role("https://d.test/h", ROLE), &a);
        let (without, _) = discord_message(&dest(Kind::Discord, "https://d.test/h"), &a);
        assert!(with.starts_with("<@&123456789012345678> **"), "{with}");
        assert!(with.chars().count() <= 1900, "{}", with.chars().count());
        assert!(without.chars().count() <= 1900);
        // The ping is not cut off, whatever the length of the text after it.
        a.title = "t".repeat(5_000);
        let (long, _) = discord_message(&discord_with_role("https://d.test/h", ROLE), &a);
        assert!(long.starts_with("<@&123456789012345678> "), "{long}");
        assert!(long.chars().count() <= 1900);
    }

    #[test]
    fn webhook_header_is_sent() {
        let c = curl_config(
            &json_with_header("https://x.test/h", "X-Api-Key", "k_123"),
            &alert(),
        );
        assert!(c.contains("header = \"X-Api-Key: k_123\"\n"), "{c}");
        assert!(
            c.contains("header = \"Content-Type: application/json\"\n"),
            "{c}"
        );
        let none = curl_config(&dest(Kind::Json, "https://x.test/h"), &alert());
        assert_eq!(none.matches("header = ").count(), 1, "{none}");
    }

    #[test]
    fn header_is_only_used_for_the_json_webhook() {
        for kind in [Kind::Ntfy, Kind::Discord, Kind::Slack] {
            let mut d = dest(kind, "https://x.test/h");
            d.header_name = "X-Api-Key".into();
            d.header_value = "k_123".into();
            let c = curl_config(&d, &alert());
            assert!(!c.contains("X-Api-Key") && !c.contains("k_123"), "{c}");
            // Even a bad name is not an error for them: the setting is not used.
            d.header_name = "bad name:".into();
            assert!(d.check().is_ok());
        }
    }

    #[test]
    fn header_name_must_be_letters_digits_and_dashes() {
        assert!(valid_header_name("X-Api-Key"));
        assert!(valid_header_name("Authorization"));
        for bad in [
            "",
            "X-Api-Key:",
            "X Api Key",
            "X-Api-Key\r\nX-Evil",
            "X_Api_Key",
            "Ключ",
            &"x".repeat(65),
        ] {
            assert!(!valid_header_name(bad), "{bad:?}");
        }
        let d = json_with_header("https://x.test/h", "X-Api-Key: evil", "k");
        let e = d.check().unwrap_err();
        assert!(e.contains("letters, digits and dashes"), "{e}");
        // send() stops before running curl, and the bad name never reaches its config.
        assert!(send(&d, &alert()).is_err());
        assert!(!curl_config(&d, &alert()).contains("evil"));
    }

    #[test]
    fn header_needs_both_a_name_and_a_value() {
        for (name, value) in [("X-Api-Key", ""), ("", "k_123")] {
            let e = json_with_header("https://x.test/h", name, value)
                .check()
                .unwrap_err();
            assert!(e.contains("both"), "{e}");
        }
        assert!(json_with_header("https://x.test/h", "", "").check().is_ok());
    }

    #[test]
    fn header_value_cannot_add_another_header() {
        let d = json_with_header("https://x.test/h", "X-Api-Key", "k\r\nX-Evil: 1\"");
        let c = curl_config(&d, &alert());
        assert!(!c.lines().any(|l| l.starts_with("X-Evil")), "{c}");
        assert!(
            c.contains("header = \"X-Api-Key: k  X-Evil: 1\\\"\"\n"),
            "{c}"
        );
    }

    #[test]
    fn template_fills_each_placeholder() {
        let a = alert();
        let cases = [
            ("title", "Pueblo West FD Disp (4364)"),
            (
                "message",
                r#"Pueblo West fire, at 960 East Saxony Drive, \"chest pain\"\nmatched: chest pain"#,
            ),
            (
                "transcript",
                r#"Pueblo West fire, at 960 East Saxony Drive, \"chest pain\""#,
            ),
            ("matched", "chest pain"),
            ("rule", "Medical"),
            ("system", "pubdtrs"),
            ("talkgroup", "4364"),
            ("talkgroup_tag", "Pueblo West FD Disp"),
            ("time", "1766300000"),
            ("transmission_id", "4364-1766299990"),
        ];
        assert_eq!(cases.len(), PLACEHOLDERS.len());
        for (name, want) in cases {
            assert!(PLACEHOLDERS.contains(&name), "{name}");
            assert_eq!(
                fill(&format!("[{{{name}}}]"), &a).unwrap(),
                format!("[{want}]")
            );
            // The sample alert fills in every one, so check() can try any template.
            assert!(fill(&format!("{{{name}}}"), &sample_alert()).is_ok());
        }
    }

    #[test]
    fn template_keeps_its_own_braces() {
        let t = r#"{"a":{"tg":{talkgroup}},"b":"{ not a name }","c":"{Title}","d":"{}","e":"{"#;
        assert_eq!(
            fill(t, &alert()).unwrap(),
            r#"{"a":{"tg":4364},"b":"{ not a name }","c":"{Title}","d":"{}","e":"{"#
        );
    }

    #[test]
    fn template_text_cannot_break_out_of_its_quotes() {
        let mut a = alert();
        a.transcript = "say \"}, \"evil\": true, \"x\": \"\\\n".into();
        assert_eq!(
            fill(r#"{"text":"{transcript}"}"#, &a).unwrap(),
            r#"{"text":"say \"}, \"evil\": true, \"x\": \"\\\n"}"#
        );
    }

    #[test]
    fn template_with_an_unknown_name_is_refused() {
        let d = json_with_template("https://x.test/h", r#"{"text":"{transcrpt}"}"#);
        let e = d.check().unwrap_err();
        assert!(
            e.contains("{transcrpt}") && e.contains("{transcript}"),
            "{e}"
        );
        // send() stops before running curl.
        assert!(send(&d, &alert()).is_err());
    }

    #[test]
    fn template_replaces_the_standard_body() {
        let mut d = json_with_template(
            "https://x.test/h",
            r#"{"id":"{transmission_id}","tg":{talkgroup}}"#,
        );
        d.header_name = "X-Api-Key".into();
        d.header_value = "k_123".into();
        let c = curl_config(&d, &alert());
        assert!(
            c.contains(r#"data-binary = "{\"id\":\"4364-1766299990\",\"tg\":4364}""#),
            "{c}"
        );
        assert!(
            c.contains("X-Api-Key: k_123") && !c.contains("title"),
            "{c}"
        );
    }

    #[test]
    fn template_is_only_used_for_the_json_webhook() {
        for kind in [Kind::Ntfy, Kind::Discord, Kind::Slack] {
            let mut d = dest(kind, "https://x.test/h");
            d.template = r#"{"id":"{transmission_id}","bad":"{nope}"}"#.into();
            assert!(d.check().is_ok());
            assert!(!curl_config(&d, &alert()).contains("4364-1766299990"));
        }
    }

    #[test]
    fn long_text_is_cut() {
        let mut a = alert();
        a.body = "x".repeat(10_000);
        let c = curl_config(&dest(Kind::Discord, "https://d.test/h"), &a);
        assert!(c.len() < 2400, "{}", c.len());
        let c = curl_config(&dest(Kind::Ntfy, "https://n.test/t"), &a);
        assert!(c.len() < 3400, "{}", c.len());
    }

    #[test]
    fn address_is_hidden_in_messages() {
        assert_eq!(
            host_of("https://ntfy.sh/my-secret-topic"),
            "https://ntfy.sh/…"
        );
        assert_eq!(
            host_of("http://192.168.1.5:8080/a/b"),
            "http://192.168.1.5:8080/…"
        );
        assert_eq!(
            redact("curl: (22) error at https://ntfy.sh/s", "https://ntfy.sh/s"),
            "curl: (22) error at https://ntfy.sh/…"
        );
    }

    /// A one-request web server on localhost, to see what curl really sends.
    fn fake_server(status: &str) -> (String, std::thread::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/topic", l.local_addr().unwrap());
        let status = status.to_string();
        let h = thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 2048];
            loop {
                let n = s.read(&mut buf).unwrap();
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_string();
                if let Some(i) = text.find("\r\n\r\n") {
                    let len = text[..i]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if got.len() >= i + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let _ = s.write_all(
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            );
            String::from_utf8_lossy(&got).to_string()
        });
        (url, h)
    }

    #[test]
    fn really_posts_through_curl() {
        std::env::set_var("NO_PROXY", "*");
        std::env::set_var("no_proxy", "*");
        if check_curl().is_err() {
            eprintln!("curl not installed; skipping");
            return;
        }
        let (url, h) = fake_server("200 OK");
        let mut d = dest(Kind::Ntfy, &url);
        d.token = "tk_secret".into();
        send(&d, &alert()).unwrap();
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /topic HTTP/1.1"), "{req}");
        assert!(req.contains("Title: Pueblo West FD Disp (4364)"), "{req}");
        assert!(req.contains("Authorization: Bearer tk_secret"), "{req}");
        assert!(req.ends_with("matched: chest pain"), "{req}");
        assert!(req.contains("\"chest pain\""), "{req}");
    }

    #[test]
    fn discord_role_ping_really_posts_through_curl() {
        std::env::set_var("NO_PROXY", "*");
        std::env::set_var("no_proxy", "*");
        if check_curl().is_err() {
            return;
        }
        let (url, h) = fake_server("204 No Content");
        send(&discord_with_role(&url, ROLE), &alert()).unwrap();
        let req = h.join().unwrap();
        assert!(req.contains("Content-Type: application/json"), "{req}");
        assert!(
            req.contains("{\"content\":\"<@&123456789012345678> **Pueblo West FD Disp (4364)**\\n"),
            "{req}"
        );
        assert!(
            req.ends_with(
                "\"allowed_mentions\":{\"parse\":[],\"roles\":[\"123456789012345678\"]}}"
            ),
            "{req}"
        );
    }

    #[test]
    fn webhook_header_really_posts_through_curl() {
        std::env::set_var("NO_PROXY", "*");
        std::env::set_var("no_proxy", "*");
        if check_curl().is_err() {
            return;
        }
        let (url, h) = fake_server("200 OK");
        send(&json_with_header(&url, "X-Api-Key", "k_secret"), &alert()).unwrap();
        let req = h.join().unwrap();
        assert!(req.contains("\r\nX-Api-Key: k_secret\r\n"), "{req}");
        assert!(req.contains("Content-Type: application/json"), "{req}");
        assert!(
            req.ends_with(
                "\"talkgroup\":4364,\"time\":1766300000,\"transmission_id\":\"4364-1766299990\"}"
            ),
            "{req}"
        );
    }

    #[test]
    fn template_really_posts_through_curl() {
        std::env::set_var("NO_PROXY", "*");
        std::env::set_var("no_proxy", "*");
        if check_curl().is_err() {
            return;
        }
        let (url, h) = fake_server("200 OK");
        let t = "{\n  \"text\": \"{transcript}\",\n  \"tg\": {talkgroup}\n}";
        send(&json_with_template(&url, t), &alert()).unwrap();
        let req = h.join().unwrap();
        let body = &req[req.find("\r\n\r\n").unwrap() + 4..];
        assert_eq!(
            body,
            "{\n  \"text\": \"Pueblo West fire, at 960 East Saxony Drive, \\\"chest pain\\\"\",\n  \"tg\": 4364\n}"
        );
    }

    #[test]
    fn server_error_is_reported_without_the_address() {
        std::env::set_var("NO_PROXY", "*");
        std::env::set_var("no_proxy", "*");
        if check_curl().is_err() {
            return;
        }
        let (url, _h) = fake_server("403 Forbidden");
        let e = send(&dest(Kind::Discord, &url), &alert()).unwrap_err();
        assert!(
            e.contains("403") || e.to_lowercase().contains("error"),
            "{e}"
        );
        assert!(!e.contains("/topic"), "{e}");
    }

    #[test]
    fn sender_reports_each_alert() {
        let log: Arc<Mutex<Vec<(u32, bool)>>> = Arc::new(Mutex::new(Vec::new()));
        let l2 = log.clone();
        let s = Sender::new(Arc::new(move |a, r| {
            l2.lock().unwrap().push((a.talkgroup, r.is_ok()))
        }));
        // Nothing listens on port 9 of localhost, so curl fails fast.
        std::env::set_var("NO_PROXY", "*");
        assert!(s.queue(dest(Kind::Json, "http://127.0.0.1:9/x"), alert()));
        drop(s);
        assert_eq!(log.lock().unwrap().as_slice(), &[(4364, false)]);
    }
}
