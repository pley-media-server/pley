# Keep your Pley server secure

Before you open Pley to the internet, use HTTPS, turn on two-step sign-in for
administrators and turn off what you don't use. Only administrators can change
the server's settings. To protect your own account, see
[Your account](../watch/your-account.md).

## What's on from the start

- Making the first administrator takes a setup code that only the server's own
  computer or log shows.
- Passwords have at least 8 characters, and common ones are refused.
- After 5 wrong passwords in 15 minutes, that device or network has to wait before it
  can try the account again. PINs and two-step codes have the same limit.
- Pley's apps sign in on a Pley page or with a code, so an app never sees the
  password.
- An app or a browser that isn't used for 90 days is signed out.
- Apps by other publishers can't sign in. **Settings → Server → Apps → Apps by
  other publishers** lets them.
- Search engines are asked to leave your server out.

[What Pley contacts](../reference/privacy.md) lists every outside service the
server uses.

## Before you open Pley to the internet

1. Create your administrator account first, while only your home can reach
   the server.
2. Choose how people connect. A VPN such as Tailscale opens nothing to the
   internet: see [Watch away from home](remote-access.md).
3. For a public address, use HTTPS through a
   [reverse proxy](reverse-proxy.md). Pley has no HTTPS of its own.
4. If the proxy runs on the same computer as Pley, you can
   [close Pley's own port](reverse-proxy.md#close-pleys-own-port), so that nobody
   goes around the proxy.
5. Have every administrator turn on
   [two-step sign-in](../watch/your-account.md#turn-on-two-step-sign-in).
6. In **Settings → Network**, turn off **Plex-compatible API** and
   **Jellyfin-compatible API** if you use no tool or app that needs them. If
   one has a port of its own (such as 32400 or 8096), keep that port closed on
   your router.
7. Where you can, give Pley your media folders read-only, such as with `:ro` in
   Docker.
8. Keep Pley [up to date](../install/updating.md). Only the latest release gets
   security fixes, and Pley doesn't tell you when there is one.

> [!WARNING]
> Never forward Pley's own port on your router. Over plain HTTP, others on the
> way can read passwords and see what you watch.

## Require two-step sign-in

With two-step sign-in, Pley asks for a code from an authenticator app after the
password. Everyone turns it on for themselves, in
[their account](../watch/your-account.md#turn-on-two-step-sign-in).

To require it of everyone, set it up on your own account first. Then turn on
**Settings → Server → Sign-in → Require two-step sign-in** and choose **Save**.
People who haven't set it up are signed out, and set it up the next time they
sign in. Managed profiles have no password, so nothing changes for them. **2FA
not set up** marks who is left in **Settings → Users**.

When someone has lost their phone and their recovery codes, open **Settings →
Users**, click the person, and choose **Turn off** beside **Two-step sign-in**.

Jellyfin apps can't ask for the code. Someone who uses one
[signs in there with a token](../apps/jellyfin-apps.md#with-two-step-sign-in).

## Give each tool its own token

Tools such as Kometa or Tautulli use a token instead of a password.
[Make one for each tool](../integrations.md#make-a-token), tick only what it
needs, and set **Only from**. **Revoke** stops a token at once.

## Sign out a device or an app

| Whose | Where |
|---|---|
| Yours | **Account → Profile and Security**, under **Devices** and **Apps** |
| Someone else's | **Settings → Users**, click the person, then the **Devices** tab. **Sign out everywhere** ends every browser and app |

Do this for a lost phone or a device you don't know. If someone may know the
password, change it as well: that signs out every other device and app, and ends
the account's tokens.

Allow a sign-in only when you started it yourself. Never enter a code that someone
sends you: it signs their device in to your account.

## Logs and fail2ban

Pley doesn't write failed sign-ins to its log, so fail2ban has nothing to read
there. Pley's own limits on wrong passwords are always on.

## Report a security problem

[SECURITY.md](../../../SECURITY.md) says how to report a vulnerability
privately, and lists every protection in detail.
