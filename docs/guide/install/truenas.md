# Install Pley on TrueNAS

Add Pley from the **Apps** page and point it at your media. You need TrueNAS
24.10.2.2 or newer.

## Install

1. Open **Apps**. If TrueNAS asks for a pool for apps, choose one.
2. Choose **Discover Apps**, search for **Pley** and choose **Install**.
3. Under **Storage Configuration**, find **Pley Media Storage**. Set **Type** to
   **Host Path**, and **Host Path** to the folder with your movies, like
   `/mnt/tank/media`. If your shows are somewhere else,
   [add that folder too](#add-another-media-folder). The other settings work as
   they are.
4. Choose **Install** at the bottom and wait until Pley is **Running**.
5. Select Pley in the list. Under **Workloads**, open the logs of the `pley`
   container. Near the end, after `setup?code=`, is your setup code, like
   `ABCD-EFGH`. Write it down.
6. Choose **Web UI**.
7. [Make your account](../quick-start.md#2-make-your-account) with that code, and
   add your movies. In Pley, your folder is `/media`.

Pley keeps its own data in a dataset that TrueNAS makes and hides. To reach those
files yourself, set **Pley Config Storage** to a **Host Path** when you install. You
can't change it later. The user `apps` must be able to write there.

## Let the apps find Pley

In the Pley apps, choose **Enter an address** and type your server's address with
the port, like `192.168.1.10:30750`.

For the apps to find Pley by themselves, choose **Edit**, turn on **Host Network**
under **Network Configuration**, then choose **Update**. This also lets you
[turn on Google Cast and AirPlay](../watch/casting-and-remote.md#turn-on-google-cast-and-airplay).
Pley's port is then 7539.

## Add another media folder

1. Select Pley in the list and choose **Edit**.
2. Under **Additional Storage**, choose **Add**.
3. Set **Type** to **Host Path**, turn on **Read Only**, and set **Mount Path** to
   `/media2` and **Host Path** to the folder.
4. Choose **Update**.

In Pley, the folder is `/media2`.

## Graphics card

A graphics card, or the graphics built into the processor, converts video much
faster. Select Pley in the list and choose **Edit**. Under **Resources
Configuration**, then:

<!-- tabs -->

#### Intel or AMD

1. Turn on **Passthrough available (non-NVIDIA) GPUs**.
2. Choose **Update**.

Intel graphics work from the 5th generation on.

#### NVIDIA

1. If you see no NVIDIA card, open **Apps → Configuration → Settings**, turn on
   **Install NVIDIA Drivers** and choose **Save**. Then edit Pley again.
2. Turn on **Use this GPU** for your card.
3. Choose **Update**.

<!-- /tabs -->

Then [check that Pley uses the card](../server/transcoding.md#check-that-its-used).

## Live TV recordings

Recordings go with Pley's own data, on the pool for apps. An hour of HD takes about
8 GB. To keep them somewhere else:

1. Make a dataset outside your media, and
   [let the user `apps` write in it](#let-pley-read-your-media).
2. [Add it as a folder](#add-another-media-folder), with **Read Only** off and
   **Mount Path** set to `/recordings`.
3. In Pley, open **Settings → Live TV → Recording** and turn on **Record Live TV**.
   Set **Recordings folder** to `/recordings` and choose **Save**.

## Let Pley read your media

Pley opens your folders as TrueNAS's user `apps` (568). If a library stays empty,
give that user access:

1. Open **Datasets**, select the dataset with your media, and choose **Edit** under
   **Permissions**.
2. Choose **Add Item**. Set **Who** to **User** and **User** to `apps`.
3. Under **Permissions**, choose **Read**. If there are boxes to tick, tick **Read**
   and **Execute**. For recordings, give **Modify** too.
4. Turn on **Apply permissions recursively**, then choose **Save Access Control
   List**.

## Update

When TrueNAS has a new version of Pley, select it in the list and choose **Update**
in its menu. Your data stays. TrueNAS can get a version later than Pley's other
downloads.

## Uninstall

Stop Pley in the list, then choose **Delete**. To delete your accounts, libraries,
watch history and Live TV recordings too, turn on **Remove iXVolumes**. Your movies
stay.

## If it doesn't work

- **A library stays empty.** Choose `/media` in Pley, and
  [let Pley read your media](#let-pley-read-your-media).
- **You can't find Pley in Discover Apps.** Refresh the catalog on that page, and
  check that your TrueNAS is new enough.
- **With Host Network on, Pley doesn't start.** Another app or program uses port
  7539.
- **Video that Pley converts keeps stopping.** Use a [graphics card](#graphics-card),
  or edit Pley and raise **CPUs** under **Resources Configuration**. TrueNAS gives
  it 2.
