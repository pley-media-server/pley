# People and profiles

Give each person their own watch history, lists and settings, and choose which
libraries they see. Only administrators can do this. If you were invited to
someone else's Pley, see [Join someone's server](../join-a-server.md).

## Profile or account

| Kind | Signs in with | Use it for |
|---|---|---|
| Managed profile | Nothing: you switch to it from "Who's watching?" | A child or a guest |
| Regular account, member of this home | Username and password | Someone who lives with you and has their own phone |
| Regular account, not a member | Username and password | A friend who watches from their own home |
| Administrator | Username and password | Someone who runs the server with you. Sees every library |

"Who's watching?" is the screen where you pick a profile. It lists the members of
your home, and never friends.

![The Who's watching? page with four profiles, one of them with a lock for its PIN](../../images/guide/whos-watching.webp)

## Add someone in your home

1. Open **Settings → Users** and choose **Add user**.
2. Choose **Regular account** or **Managed profile**.
3. On the **Profile** tab, type a **Username**: letters, digits and `_ - . @`,
   64 characters at most. It can't be changed later.
4. Type a **Display name** if people should see a different name.
5. For a regular account, type a **Password** of 8 characters or more. Common
   passwords are refused.
6. Leave **Member of this home** on.
7. On the **Access** tab, choose the libraries. For a child, set an
   [age limit](age-limits.md) here too.

   ![The Access tab of the Add user window, with two libraries ticked and an age limit for a child](../../images/guide/add-user.webp)

8. Choose **Add user**.

The person appears in the list, and in "Who's watching?" on every device in
your home.

To change someone later, click them in the list, make the change and choose
**Save**. On the **Profile** tab, typing a **Password** turns a managed profile
into a regular account, and **Administrator** makes a regular account an
administrator.
[Every setting](../reference/settings.md#users) lists the rest.

In the Android phone app, all of this is under **Me → Manage server**, except
making someone an administrator.

## Invite a friend

An invitation is a link. Your friend opens it and chooses their own username
and password.

1. Open Pley at the address your friend will use, such as
   `https://media.example.com`. The link starts with the address in your
   browser, so one made at `http://192.168.1.10:7539` works only in your home.
2. Open **Settings → Invitations** and choose **New invitation**.
3. Set **Link expires** (7 days unless you change it) and **Number of
   sign-ups** (1 unless you change it).
4. Choose the libraries, and an age limit if you want one.
5. Choose **Create link**, then copy the link and send it yourself. Pley sends
   no email.

Your friend appears under **Settings → Users** once they join. **Delete
invitation** stops the link. Accounts already made with it stay.

Your friend can watch only if your server can be reached from outside. See
[Watch away from home](remote-access.md).

## Choose the libraries someone sees

1. Open **Settings → Users** and click the person.
2. On the **Access** tab, under **Libraries**, choose **All libraries** or
   **Only some**, then tick the ones to share.
3. Choose **Save**.

**All libraries** includes the ones you add later. The same tab decides whether
the person may ask for titles: see [Requests](../watch/requests.md).

Pley has no setting that stops one person from downloading, or that limits the
quality or bandwidth they use.

## Switch profiles

Open the menu under your picture, choose **Switch profile** (it's there once your
home has two members) and pick someone. What Pley asks for depends on the
profile you pick:

| The profile you pick | Pley asks for |
|---|---|
| Has a PIN | The PIN |
| Has no PIN, and sees no more than yours | Nothing |
| Has no PIN, sees more than yours, has a password | Its password, and its code with two-step sign-in |
| Has no PIN, sees more than yours, has no password | It stays locked until an administrator gives it a PIN |

## Set or remove a PIN

A PIN has 4 to 8 digits. For your own, open **Account → Profile and Security →
Profile PIN**. For someone else:

1. Open **Settings → Users** and click the person.
2. On the **Profile** tab, type the PIN in **Profile PIN**, or choose **Remove
   PIN**.
3. Choose **Save**.

After 5 wrong PINs, wait 15 minutes. After 100 wrong ones in a row, the PIN
stops working until you set it again.

## Disable or delete someone

Click the person under **Settings → Users**, then:

- **Disabled**, on the **Profile** tab, stops them signing in and playing. Turn
  it off again and everything is as they left it.
- **Delete** removes the account with its watch history and settings.

> [!WARNING]
> A deleted account can't be brought back, except by
> [restoring a backup](backups.md#restore-a-backup) of the whole server.

You can't delete your own account, or the last administrator.

## If it doesn't work

| What you see | What to do |
|---|---|
| Someone forgot their password | Open their account under **Settings → Users**, type a **New password** and choose **Save**. This signs them out everywhere |
| The only administrator forgot theirs | See [You forgot your password](../troubleshooting/connection.md#you-forgot-your-password) |
| Someone is missing from "Who's watching?" | Open their account under **Settings → Users** and turn on **Member of this home**. Check that **Disabled** is off |
| The invitation link doesn't open | Look at it under **Settings → Invitations**. If it's **Used** or **Expired**, make a new one. If it's **Active**, open Pley at the address your friend uses and choose **Copy link** there |
| A movie is missing for one person | Check their libraries and their [age limit](age-limits.md) |
