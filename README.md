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
- **Send test alert** sends one message so you can see it arrive.

You can add several rules, each with its own words, talkgroups and destination. For example, fire words from the fire talkgroups to one phone, and medical words from the EMS talkgroups to another.

**Quiet time** (default 120 seconds) keeps the same rule from alerting again on the same talkgroup, so a call that is repeated gives one message.

## ntfy in two minutes

1. Install the ntfy app on your phone.
2. Subscribe to a topic with a long random name, for example `pueblo-fire-q7x2k9m4w8`.
3. In the rule, choose **ntfy** and set the address to `https://ntfy.sh/pueblo-fire-q7x2k9m4w8`.
4. Press **Send test alert**.

## What it can't do

It can only match what the transcription heard. Radio audio is hard for speech recognition, and a word can come out wrong. Use short, distinctive phrases, and add a few likely misspellings as extra words. The transcript text is also in the alert, so you can see what was matched.

Alerts that can't be sent are not retried after the plugin's own two retries, and any waiting when the recorder stops are lost.

## Privacy

The address and token are secrets in the settings. They go to `curl` on its input, not on its command line, so they do not show in the process list, and they are not written to the log. The log shows only the server name.
