# Changelog

## [Unreleased]

- An Other webhook (JSON) rule can send a header with each alert, for a webhook that needs a key: set **Webhook header name** (such as `X-Api-Key` or `Authorization`) and **Webhook header value**. The value is a secret like the address: it goes to curl on its input and is never logged.
- A header name that is not letters, digits and dashes, or a name without a value (or a value without a name), is refused with a message, when the plugin starts and by **Send test alert**.
- ntfy, Discord and Slack rules ignore the setting, and a webhook rule without it sends exactly what it did before.
- An Other webhook (JSON) rule can send its own body: write it in **Webhook body template**, with placeholders such as `{transcript}`, `{talkgroup}` and `{transmission_id}` filled in from each alert, JSON-escaped. A template with an unknown placeholder, or that isn't valid JSON once filled in, is refused with a message, when the plugin starts and by **Send test alert**. Empty keeps the standard body.
- The Other webhook (JSON) body has two more fields: `time` (Unix seconds, when the transcript was made) and `transmission_id` (the call's id, unique per call; empty in a test alert), so a receiver can tell calls apart. The fields it already had are unchanged.

## [0.2.0]

- A Discord rule can ping a role: set **Discord role to ping** to the role's ID (numbers only). The message starts with the role mention, and only that role is pinged, never @everyone or @here. The ping counts toward Discord's 2,000-character limit, so the text is cut a little earlier.
- A role ID that is not just digits is refused, with a message, when the plugin starts and by **Send test alert**.
- ntfy, Slack and webhook rules are unchanged, and a Discord rule with no role sends exactly what it did before.

## [0.1.0]

- First version: alert rules over transcripts, with words, ignore words and talkgroups, sent to ntfy, Discord, Slack or a JSON webhook through curl.
- Quiet time per rule and talkgroup.
- Send test alert button.
