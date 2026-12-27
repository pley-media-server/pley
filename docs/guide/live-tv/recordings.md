# Record Live TV programs

Record a program or a whole series from the TV guide, and watch it later in any
Pley app. Recording is in beta and off until an administrator turns it on.

You need:

- A channel [with a guide](channels-and-guide.md#fix-a-channel-without-a-guide).
  Pley records programs, so you can't set a start and end time by hand.
- A free [connection](../live-tv.md#how-many-people-can-watch-at-once) when the
  program airs.
- Disk space: about 8 GB for an hour of HD.

Pley records up to 8 programs at once, each for 12 hours at most.

## Turn on recording

For administrators, in the web or desktop app.

1. Open **Settings → Live TV → Recording** and turn on **Record Live TV**.
2. Leave **Recordings folder** empty to record into Pley's data folder, or
   choose **Browse** to pick
   [a folder on a larger disk](#record-to-another-disk).
3. Choose **Check**. It says if Pley can write there, and how many hours fit.
4. Set **Who may record**: **Administrators only** (the default), **Home users**
   (people with [**Member of this home**](../server/people.md#profile-or-account)
   on), or **Everyone who watches**.
5. Set **Who sees recordings**: **Home users** (the default), **Only who asked
   for them**, or **Everyone who watches Live TV**. A profile with an age limit
   sees only its own.
6. Choose **Save**.

Pley starts 1 minute early and ends 3 minutes late, in case the program runs
over. Change it under **Extra time**.

## Record a program or a series

Use the web or desktop app for this.

1. Open **Live TV → Guide** and choose a program.
2. Choose **Record**, or **Record series** for every new episode on that
   channel.

   ![A program opened from the guide, with the Record and Record series buttons](../../images/guide/record-program.webp)

The guide marks what will be recorded. To change your mind, open the program
again and choose **Cancel recording**, or **Stop recording** once it has started.
For a program that's on, there is also a record button in the player.

For a series, open **Live TV → Recordings → Series → Options**:

- **New episodes only** is on. Turn it off to record reruns too. If your guide
  doesn't mark new episodes, Pley records each episode it finds.
- **Keep** sets how many episodes stay, from the latest one to every recording.
- **Start early** and **End late** change the extra time for this series.

**Stop series** ends it, and keeps what is already recorded.

## Watch and manage recordings

They are in **Live TV → Recordings**, in every app. They don't show in your
libraries, on Home or in search.

![The Recordings page, with what is recording now, what is coming up, the series and what is recorded](../../images/guide/recordings.webp)

In the web and desktop apps, each recording also has:

- **Keep**, so that Pley doesn't delete it for its age or to save space.
- **Delete**. If someone else asked for the same program, it stays for them.

## Limit the space recordings take

In **Settings → Live TV → Recording**:

| Setting | Default | What it does |
|---|---|---|
| **Keep free** | Automatic | Stops recording when the disk has less than this. Automatic is 5% of the disk, from 10 to 100 GB |
| **Most space for recordings** | Automatic | Stops recording when they take this much. Automatic has no limit, except on the disk of Pley's data, where it's about half the free space |
| **Delete recordings after** | Never | Deletes them at this age |
| **Make room for new recordings** | Off | When space runs short, deletes watched recordings, then the oldest |

None of these settings deletes a recording you marked **Keep**.

## Record to another disk

The folder can't be in a library's folder or hold one, and Pley needs permission
to write in it. Anyone who can open that folder can open the recordings. Do this
first, then choose the folder in **Recordings folder**.

| Pley runs on | What to do |
|---|---|
| Docker | Make a folder that the user in `PUID` can write in. [Mount it](../install/docker.md#media-folders) as `/srv/recordings:/recordings`, then choose `/recordings` |
| Unraid | Set **Recordings** in the template to a folder such as `/mnt/user/recordings`, then choose `/recordings`. See [Live TV recordings on Unraid](../install/unraid.md#live-tv-recordings) |
| Synology package | In **Control Panel → Shared Folder**, edit the folder. Under **Permissions**, choose **System internal user** and give `pley` **Read/Write** |
| Linux service | Follow the steps below |
| Windows service | In the folder's **Properties → Security → Edit → Add**, enter `NT SERVICE\pley` and give it **Modify** |

On Linux, make the folder and let the service write in it:

```sh
sudo install -d -o pley -g pley /srv/recordings
sudo systemctl edit pley
```

Add these lines in the editor that opens, save, then run
`sudo systemctl restart pley`:

```ini title="/etc/systemd/system/pley.service.d/override.conf"
[Service]
ReadWritePaths=-/srv/recordings
```

Changing the folder doesn't move what is already recorded.

## If it doesn't work

- **There is no Record button.** Recording is off, your account may not record,
  or you're in an app that only plays recordings. In the web app, the program
  says which.
- **A program is marked Conflict.** Other recordings take every connection at that
  time. Cancel one of them.
- **A recording failed.** See
  [A recording failed](../troubleshooting/live-tv.md#a-recording-failed).
