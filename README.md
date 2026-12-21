# Transcript alerts

A Trunk Recorder Pro plugin that sends you a message when chosen words or phrases are said in a call's transcript: "working fire", "mayday", "entrapment". The message goes to your phone through [ntfy](https://ntfy.sh), or to a Discord or Slack webhook, or to any other webhook that takes JSON.

It reads the transcripts that another plugin makes (such as `transcribe`), so it needs one of those turned on. It does no speech recognition itself.

It is small on purpose. There is no web code in it: each alert is one run of `curl`, from a single worker thread, and finding the words is a plain text search. It suits a Raspberry Pi 3B+.

## Install

```
trunk-pro plugin install cofire719/trunk-plugin-transcript-alerts
```

You also need `curl` (already there on Raspberry Pi OS, Debian and Ubuntu). The plugin checks for it when it starts.

## Set up a rule

Open the plugin's settings and add a rule:

- **Words to listen for.** Any one is enough. Whole words, in any case, so `fire` does not match "firearm". End a word with `*` to match any ending: `evacuat*` finds evacuate, evacuating and evacuation.
- **Ignore when these are said.** A transcript with any of these gets no alert, such as `drill` or `training`.
- **Talkgroups.** Every talkgroup, only some (numbers, ranges like `1000-1099`, patterns like `507*`), or all but some.
- **Send to.** ntfy, Discord, Slack or other webhook.
- **Address.** For ntfy, the full topic address, such as `https://ntfy.sh/your-long-random-topic`. For the others, the webhook address. Typed into the settings page only. Anyone with an ntfy topic name can read it, so use a long random one.
- **Discord role to ping** (Discord only, optional). The ID of a role to ping on each alert, such as your fire-page role. See below.
- **Webhook header name and value** (Other webhook only, optional). A header to send with each alert, for a webhook that needs a key, such as `X-Api-Key` and the key, or `Authorization` and `Bearer ` and a token. Set both or neither. The name is letters, digits and dashes only.
- **Webhook body template** (Other webhook only, optional). Your own JSON body, in place of the standard one. See below.
- **Send test alert** sends one message so you can see it arrive.

You can add several rules, each with its own words, talkgroups and destination. For example, fire words from the fire talkgroups to one phone, and medical words from the EMS talkgroups to another.

**Quiet time** (default 120 seconds) keeps the same rule from alerting again on the same talkgroup, so a call that is repeated gives one message.

## Pinging a Discord role

A Discord rule can ping a role, so everyone with it gets a notification. Set **Discord role to ping** to the role's ID. To find it:

1. In Discord, turn on Developer Mode: User Settings, Advanced, Developer Mode.
2. Open Server Settings, then Roles.
3. Right-click the role and choose **Copy Role ID**. It is a long number, such as `123456789012345678`.
4. Paste it into the rule. Numbers only: anything else is refused.

The alert then starts with the role's mention. Only that role is pinged: the plugin sends `allowed_mentions` naming just that role, so `@everyone` and `@here` can never ping anyone, whatever the transcript says. If the ping shows up as plain text and notifies nobody, check that the ID is for a role in the same server as the webhook's channel. Leave the setting empty for no ping, and it is ignored on ntfy, Slack and webhook rules.

The ID is not a secret (anyone in your server can copy it), so it is shown in the settings and is not hidden like the address. It is never written to the log.

## Your own webhook body

An Other webhook rule sends this JSON by default:

```json
{"title": "...", "message": "...", "rule": "...", "system": "...", "talkgroup": 1001, "time": 1766300000, "transmission_id": "..."}
```

If your webhook wants other names or another shape, write your own in **Webhook body template**, with these filled in from each alert:

| Placeholder | What it is |
|---|---|
| `{title}` | The talkgroup's name and number |
| `{message}` | The transcript, then what it matched |
| `{transcript}` | The transcript alone |
| `{matched}` | The words it matched, comma separated |
| `{rule}` | The rule's name |
| `{system}` | The system's short name |
| `{talkgroup}` | The talkgroup number |
| `{talkgroup_tag}` | The talkgroup's name, when known |
| `{time}` | Unix seconds, when the transcript was made |
| `{transmission_id}` | The call's id, unique per call (empty in a test alert) |

For example:

```json
{
  "source": "radio",
  "id": "{transmission_id}-{rule}",
  "text": "{transcript}",
  "talkgroup": {talkgroup}
}
```

Put quotes around the text ones. `{talkgroup}` and `{time}` are numbers and can go without. Text is escaped as it is put in, so whatever was said can't break the JSON. The plugin tries the template when it starts and on **Send test alert**, and refuses it, with a message, if it names a placeholder that isn't in the list or isn't valid JSON once filled in. Leave it empty for the standard body.

## ntfy in two minutes

1. Install the ntfy app on your phone.
2. Subscribe to a topic with a long random name, for example `pueblo-fire-q7x2k9m4w8`.
3. In the rule, choose **ntfy** and set the address to `https://ntfy.sh/pueblo-fire-q7x2k9m4w8`.
4. Press **Send test alert**.

## What it can't do

It can only match what the transcription heard. Radio audio is hard for speech recognition, and a word can come out wrong. Use short, distinctive phrases, and add a few likely misspellings as extra words. The transcript text is also in the alert, so you can see what was matched.

Alerts that can't be sent are not retried after the plugin's own two retries, and any waiting when the recorder stops are lost.

## Privacy

The address, token and webhook header value are secrets in the settings. They go to `curl` on its input, not on its command line, so they do not show in the process list, and they are not written to the log. The log shows only the server name.
