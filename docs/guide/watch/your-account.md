# Change your password, PIN, language and theme

These settings are in the web and desktop apps: choose your picture at the top
right, then **Account**. On an Android phone, **Me → Manage your account on the
web** opens them. The phone and TV apps have the language, the theme and
**Switch profile** too.

If you run the server and want to change someone else's account, see
[People and profiles](../server/people.md).

## Change your name and picture

In **Account → Profile and Security**, type a **Display name** and choose
**Save**. Choose **Add picture** to upload a JPEG, PNG, WebP or GIF smaller than
10 MB. The username you sign in with stays the same.

## Change your password

1. In **Account → Profile and Security**, go to **Change password**.
2. Enter your current password, then the new one twice. It needs 8 characters or
   more.
3. Choose **Update password**.

> [!IMPORTANT]
> This signs you out on every other browser, phone and TV, and stops the tokens
> you made for other apps.

## Lock your profile with a PIN

A PIN keeps the others in your home from switching to your profile.

1. In **Account → Profile and Security**, go to **Profile PIN**.
2. Enter a PIN of 4 to 8 digits and your password.
3. Choose **Set PIN**.

A profile without a password can't do this. An administrator sets its PIN.

To change profile, choose **Switch profile** in the menu under your picture. It's
in **Me** on an Android phone, and in **Settings → Profile** on a TV.

## Turn on two-step sign-in

With it on, signing in takes your password and a code from your phone. You need
an authenticator app, such as Google Authenticator, Microsoft Authenticator,
1Password or Bitwarden.

1. In **Account → Profile and Security**, go to **Two-step sign-in** and choose
   **Set up**. Enter your password.
2. Scan the QR code with the authenticator app.
3. Enter the 6-digit code the app shows.
4. Save the ten recovery codes somewhere safe, then choose **I've saved them**.
   Each one signs you in once if you lose your phone. They aren't shown again.

Devices already signed in stay signed in. When you change phones, choose **Use
another app** while you still have the old one.

Jellyfin apps can't ask for the code. They need
[a token](../apps/jellyfin-apps.md#with-two-step-sign-in) instead.

## Sign out a device you don't use

In **Account → Profile and Security**, **Devices** lists browsers and desktop
apps, and **Apps** lists phones, TVs and Kodi. Choose **Sign out** next to one.
**Sign out all others** ends every browser and desktop app but this one.

To sign out on the device in front of you, or use another server there, see
[Change servers or sign out](../join-a-server.md#change-servers-or-sign-out). To
sign in a TV with the code it shows, see
[Sign in on a TV](../join-a-server.md#sign-in-on-a-tv).

## Choose a theme

| App | Where to find it |
|---|---|
| Web, desktop | **Account → Appearance** |
| Android phone | **Me → Settings → Appearance** |
| Android TV, Samsung, LG, Roku | **Settings → Appearance** |
| Kodi | **Settings → Screens → Appearance**, in Pley's menu |

**Midday**, **Starlight**, **Greenlight** and **Sunshine** are light. The others
are dark. **Accent** changes the color of buttons and links. Each profile keeps
its own theme on each device.

![The Appearance page, with a preview of each of Pley's themes and the accent colors](../../images/guide/themes.webp)

## Change the language

Pley is in English, French, Spanish, German, Polish, Turkish, Chinese
(Simplified and Traditional), Japanese and Korean.

In **Account → Language**, choose a language, or **Automatic** to follow each
device. **Language** is also in **Me → Settings** on an Android phone, and in
**Settings → Profile** on a TV. Your choice applies on every device you sign in
on. **Date format** and **Time format** are for this device only. On the sign-in
page, the globe changes the language before you sign in (not in Kodi).

**Account → Language** also sets the audio and subtitles your videos start with.
See [Subtitles and audio](subtitles-and-audio.md).

Titles and summaries are in one language for the whole server. An administrator
chooses it in **Settings → Metadata**, under **Titles and summaries**.

To report or fix a wrong translation, see
[Correct a translation](../develop/contributing.md#correct-a-translation).

## If it doesn't work

- **You forgot your password.** Ask an administrator to set a new one. Pley sends
  no reset email. If you are the only administrator, see
  [You forgot your password](../troubleshooting/connection.md#you-forgot-your-password).
- **You lost the phone with your authenticator app.** Use a recovery code, or see
  [what to do without one](../troubleshooting/connection.md#you-lost-the-phone-with-your-authenticator-app).
- **Your PIN is locked, or Pley says "too many attempts".** See
  [Too many attempts](../troubleshooting/connection.md#pley-says-too-many-attempts-or-a-pin-is-locked).
