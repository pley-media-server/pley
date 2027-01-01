# Send notifications with webhooks

Have Pley post in Discord when a movie is added, notify your phone when someone
makes a request, or start a script when something plays. You need to be an
administrator, in a browser or the desktop app. Webhooks are in beta.

## Add a webhook

1. Open **Settings → Webhooks** and choose a service, or **Add webhook** if you
   already have one.
2. In **Address**, paste the address the service gave you. The table below says
   where to find it.
3. Under **Events**, tick what you want to hear about.
4. Choose **Send test**, and check that the message arrives.
5. Choose **Add webhook**.

![A new webhook for Discord, with its address and events](../../images/guide/webhook.webp)

| Service | Where its address is |
|---|---|
| **Discord** | The channel's settings, **Integrations → Webhooks → New Webhook → Copy Webhook URL** |
| **Slack or Mattermost** | In Slack, your app's **Incoming Webhooks → Add New Webhook to Workspace**. In Mattermost, **Integrations → Incoming Webhooks**. Rocket.Chat's incoming webhooks work too |
| **Telegram** | `https://api.telegram.org/bot<token>/sendMessage?chat_id=<chat id>`, with the token that @BotFather gave your bot |
| **ntfy** | Your topic, like `https://ntfy.sh/my-topic` |
| **Gotify** | `https://gotify.example.com/message?token=<token>`, with an application's token |
| **Home Assistant** | `http://192.168.1.20:8123/api/webhook/<webhook id>`, from a [webhook trigger](#start-a-home-assistant-automation) |
| **Custom** | Any address that takes JSON, like one from n8n, Node-RED or a script |

> [!IMPORTANT]
> Keep these addresses to yourself. Whoever has one can post there too.

Messages are in the language chosen in **Settings → Server**.

## Choose what is sent

- **Only some libraries:** open **Filter by libraries or users** and choose
  them. Live TV and requests aren't in a library, so they are always sent.
- **Only some users:** choose them in the same place. It limits playback and
  requests, not titles added.
- **A key in a header:** some services want one, like a protected ntfy topic.
  Add it under **Headers**.

To see what a message looks like before you save, open **Preview** and choose an
event. Its titles and names are made up.

To pause a webhook, turn off its switch in the list.

## See what was sent

Open **Deliveries** beside a webhook for its last 50 messages, and why one
failed. **Send again** repeats a failed one.

When a service is down, Pley tries again for up to a day. Messages about
playback are dropped after 5 minutes, as they would come too late.

## Start a Home Assistant automation

To control players or see what plays in Home Assistant, [add
Pley](home-assistant.md) instead. A webhook is enough to start an automation.

1. In Home Assistant, make an automation with a **Webhook** trigger and copy its
   webhook id.
2. In Pley, add a webhook for **Home Assistant** with that id in its address.
3. Use `trigger.json` in the automation. This one dims the lights while
   something plays on one TV:

```yaml
triggers:
  - trigger: webhook
    webhook_id: pley-living-room
    allowed_methods: [POST]
    local_only: true
conditions:
  - condition: template
    value_template: "{{ trigger.json.data.device.name == 'Living room TV' }}"
actions:
  - choose:
      - conditions: "{{ trigger.json.type in ['playback.started', 'playback.resumed'] }}"
        sequence:
          - action: light.turn_on
            target: { entity_id: light.living_room }
            data: { brightness_pct: 10 }
      - conditions: "{{ trigger.json.type in ['playback.paused', 'playback.stopped'] }}"
        sequence:
          - action: light.turn_on
            target: { entity_id: light.living_room }
            data: { brightness_pct: 80 }
```

## Use your own service

**Custom** sends Pley's JSON, signed so that your service can check it came
from Pley. Copy the signing secret when you add the webhook: Pley shows it only
once. **New secret**, in the webhook's settings, makes another, and the old one
works for 24 more hours.

[WEBHOOKS.md](../../WEBHOOKS.md) has every event, its fields, and how to check
the signature.

## If it doesn't work

| What you see | What to do |
|---|---|
| **Couldn't connect** | Check the address. If Pley runs in Docker, type the computer's address instead of `localhost` |
| **HTTP 401**, **403** or **404** | The service no longer knows the address or its key. Make a new one there |
| **It redirects** | Type the address it leads to, often the same one with `https://` |
| **Its address can't be read** | Pley was moved without its `secret.key`. Edit the webhook and enter the address again, and its headers if it had any |
| A movie isn't announced | A file renamed or moved isn't a new title |
