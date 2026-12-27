# Join someone's Pley server

You got an invitation to a Pley server. Make your account in a browser, then get
the app for your phone or TV. You don't need Pley Media Server: that is for the person
who runs the server.

## Accept the invitation

1. Open the link you were sent. It looks like
   `https://media.example.com/invite/…`.
2. Type a **Username** (letters, digits and `_ - . @`) and a **Password** of at
   least 8 characters. **Your name** is optional.
3. Choose **Create account**. You're signed in, and you can watch in the browser
   right away.

![An invitation to a Pley server, with a username, a name and a password filled in above Create account](../images/guide/invitation.webp)

Some servers ask everyone for two-step sign-in. If yours does:

1. On a phone, tap **Open in an authenticator app**. On a computer, scan the QR
   code with an authenticator app on your phone.
2. Type the 6-digit code the app shows for Pley, then choose **Turn on and sign
   in**.
3. Save the recovery codes, then choose **I've saved them**. Each one signs you
   in once if you lose your phone.

Write down the server's address, because every app asks for it. It is the start
of the link, up to `/invite`: here, `https://media.example.com`.

## Get the app

| You watch on | Use |
|---|---|
| Android phone or tablet | [Pley for Android](apps/android.md) |
| iPhone or iPad | [The browser](apps/web.md), or [an app made for Jellyfin](apps/jellyfin-apps.md) |
| Apple TV | [An app made for Jellyfin](apps/jellyfin-apps.md) |
| Android TV, Google TV, Fire TV | [Pley for Android TV](apps/android-tv.md) |
| Samsung TV | [Pley for Samsung TVs](apps/samsung.md) |
| LG TV | [Pley for LG TVs](apps/lg.md) |
| Roku | [Pley for Roku](apps/roku.md) |
| Another TV | A streaming stick or box from this list |
| Kodi | [Pley's add-on](apps/kodi.md) |
| Computer | [The browser](apps/web.md), or [the desktop app](apps/desktop.md) |

Each page has the download and the steps to install it. Samsung, LG and Roku
take longer than the others: you turn on developer mode first, and install the
app from a computer.

## Sign in on an Android phone

1. Open Pley and tap **Enter an address**. At the home of the person who runs
   the server, it may already be listed under **On this network**.
2. Type the server's address and tap **Connect**.
3. Tap **Continue in browser**. If the browser asks, sign in with your username
   and password.
4. Tap **Allow**. Pley opens on Home.

## Sign in on a TV

You approve the TV from your phone or computer, so you don't type your password
on it.

1. Open Pley on the TV, choose **Enter an address**, type the server's address
   and choose **Connect**.
2. The TV shows a QR code and a code of eight letters. Scan the QR code with
   your phone, or open the address shown, such as
   `https://media.example.com/link`, in a browser.

   ![Pley's sign-in on a TV: a QR code, the address to open and a code of eight letters](../images/guide/tv-sign-in.webp)

3. Sign in if you're asked to. Check that the code is the one on your TV, or type
   the TV's letters.

   ![Pley's Sign in on your TV page, with the code from the TV and a Continue button](../images/guide/link.webp)

4. Choose **Continue**, then **Allow**. Pley opens on the TV.

If you're already signed in somewhere, you can type the code there instead:

- **Android phone app:** **Me → Link a TV**
- **Web and desktop apps:** **Account → Profile and Security → Apps → Sign in on
  a TV**

The TV may call this **Link a TV** or **Link a device**.

> [!WARNING]
> Only allow a code that is on a screen in front of you. Someone who sends you one
> is trying to sign in as you.

## Change servers or sign out

| Pley on | Another server | Sign out |
|---|---|---|
| Android phone or tablet | **Me → Switch server** | **Me → Sign out** |
| TVs and Roku | **Settings → Server → Switch server** | **Settings → Sign out** |
| Computer (the desktop app) | **Servers and downloads** in the account menu | **Sign out** in the account menu |
| Browser | Open its address | **Sign out** in the account menu |

In Kodi, choose your picture at the top of Pley's menu for both.

## If it doesn't work

| What you see | What to do |
|---|---|
| **This invitation can't be used** | The link is incomplete, has expired or was already used. Ask for a new one. |
| The link doesn't open at all | If it starts with an address such as `http://192.168.1.10`, it works only in that person's home. Ask for one with the server's public address, or how to connect to their VPN. |
| An app says the address isn't encrypted | Away from the server's home, phone and TV apps sign in only at an `https://` address. Ask for it. |
| You forgot your password | Pley sends no email. The person who runs the server sets a new password for you. |
| A library or title isn't there | The person who runs the server chooses what each account sees. |

For anything else, see
[Connecting and signing in](troubleshooting/connection.md).

Next: [Home, browsing and search](watch/home-and-search.md).
