# Live TV channels and TV guide

Find and watch channels in the apps. If you run the server, you can also hide
the channels nobody watches and fix the ones without a guide. To add channels
first, see [Set up Live TV](../live-tv.md).

## Find a channel

Open **Live TV** in the menu. **Guide** shows what's on over the next two days,
and **Channels** lists the channels. Kodi has no guide by time: open a channel's
**Schedule** for its next six hours.

![The Live TV guide, with what each channel shows now and later in the evening](../../images/guide/guide.webp)

- **Search** by channel name, by number, or by the title of a program that's on.
- Choose the star on a channel to put it in **Favorites**. Your favorites are
  yours alone, on all your devices.
- **Recently watched** has the last channels you played.

Live TV can't be paused or rewound. To watch a program later,
[record it](recordings.md).

## Change channels while you watch

| App | Next or previous | Channel list | By number |
|---|---|---|---|
| Web, desktop | <kbd>↑</kbd> <kbd>↓</kbd> | <kbd>G</kbd> or <kbd>C</kbd> | Yes |
| Android phone | Swipe up or down | **Channels** | No |
| Android TV | Up, Down | OK | Yes |
| Samsung | Up, Down or CH | OK (twice in **Pley**, once in **Pley (native)**) or CH LIST | Yes |
| LG | Up, Down or CH | OK | Yes |
| Roku | Up, Down | Left | No |
| Kodi | Next, Previous | Back to the Live TV page | On the Live TV page |

![The list of channels beside the channel that plays on an LG TV, with what each one shows now](../../images/guide/tv-channel-list.webp)

## Hide channels and groups

For administrators. What you hide disappears for everyone, you included.

1. Open **Settings → Live TV → Groups**. Turn off each group you don't want.
   **Hide all** turns off every group of a country or region.
2. For single channels, open **Settings → Live TV → Channels**. Find them with
   the search box or the two lists beside it, and tick them. The box at the top of
   the list ticks every channel found.
3. Choose **Hide**.

What you hide stays hidden when Pley reads the source again. Pley also leaves
out channels that don't play, and tries them again every few hours. To list them
anyway, turn off **Leave out channels that don't play** in **Options**.

## Rename or renumber a channel

In **Settings → Live TV → Channels**, choose the pencil on the channel and change
its **Name** or **Number**. Leave a field empty to go back to the source's.

Channels are listed by number. Their logos come from the source.

## Fix a channel without a guide

Pley matches channels to the guide by their id, then by their name. When neither
fits, choose the guide channel yourself:

1. Open **Settings → Live TV → Channels**. In the list that says **Shown and
   hidden**, choose **Without a guide**.
2. Choose the pencil on a channel.
3. In **Guide channel**, enter the channel's id in your guide, such as
   `news.example`. The id is the `channel id` in the XMLTV file.

   ![The window that edits a channel, with an id typed in Guide channel](../../images/guide/channel-editor.webp)

4. Choose **Save**.
5. In **Sources**, choose **Read again now**.

To take one channel from another guide, enter that guide's address, `#`, and the
id:

```text
https://example.com/guide.xml.gz#news.example
```

## Use your own XMLTV guide

Edit the source and enter the guide in **Guide (XMLTV)**: a web address, or the
path of a file on the server such as `/srv/guides/guide.xml`. The guide can be
compressed (`.gz`). A file on a network share doesn't work. On Windows, put
`file://` in front, as in `file://C:\guides\guide.xml`. In Docker, mount the
file's folder and enter the path it has inside the container.

If your provider has no guide, search the web for an XMLTV guide of your country
and enter its address.

**Guide kept ahead**, in **Options**, sets how many days Pley keeps (7 by
default). The apps show two of them. A series you [record](recordings.md) uses
them all.

## If it doesn't work

- **Live TV isn't in the menu.** The server has no channels, or your account may
  not watch them. Ask its administrator to
  [check your access](../troubleshooting/live-tv.md#live-tv-isnt-there-for-someone).
- **The guide is some hours off.** See
  [Programs show at the wrong time](../troubleshooting/live-tv.md#programs-show-at-the-wrong-time).
- **The guide is empty.** See
  [Channels have no programs](../troubleshooting/live-tv.md#channels-have-no-programs).
- **A channel disappeared.** See
  [A channel is missing](../troubleshooting/live-tv.md#a-channel-is-missing).
- **A channel stops or stutters.** See
  [A channel stutters](../troubleshooting/live-tv.md#a-channel-stutters-or-shows-jagged-lines).
