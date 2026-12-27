# Kids and age limits

Set an age limit on a profile, and movies and shows above it disappear from
that profile. Labels show or hide single titles. Only administrators can do
this.

## Set an age limit

1. Open **Settings → Users** and click the person, or choose **Add user** to
   [make a profile](people.md#add-someone-in-your-home) for a child.
2. On the **Access** tab, choose an **Age limit**:

   | Limit | What you choose |
   |---|---|
   | **By rating** | A country's **Rating system** and the highest **Rating** to allow, such as PG |
   | **By age** | An **Age** from 0 to 21 |
   | **By birthday** | The **Birthday month** and **Year**. The limit goes up every year by itself and ends at 21 |

3. Choose **Save**.

A limit covers every country's ratings: a profile limited to PG also gets the
titles that other countries rate for the same age or younger. **Rating system**
starts on your server's country, which you choose in **Settings → Server →
Country**.

Administrators can't have an age limit, so give a child a managed profile or a
regular account. A child with a phone or tablet of their own needs a regular account,
because a managed profile can't sign in.

## What a limit hides

| Titles | With an age limit |
|---|---|
| Movies and shows rated above the limit | Hidden |
| Movies and shows without a rating | Hidden |
| One episode or season rated above the limit | Hidden, the rest of the show stays |
| Audiobooks | Hidden, as they have no ratings |
| Music | Always shown |
| Live TV | Off, unless you [allow it](#live-tv-and-requests) |

A hidden title is gone from Home, search, libraries and every app. A library with
nothing left to show, such as Audiobooks, stays in the menu until you leave it out
under **Access → Only some**. The files
themselves aren't covered: anyone who can open your media folders on the network
can play them.

## Add ratings to your movies

Movies get their ratings from TMDB or from NFO files. If you see **Unrated
movies are hidden** under the age limit,
[add a TMDB API key](../libraries/metadata.md#add-a-tmdb-api-key).

To rate one title yourself, open its page, choose **More actions → Edit
details…**, fill in **Content rating** and save.

## Always show or hide a title

Put a label on the titles first, then add the label to the person's exceptions.

1. Open the title's page and choose **More actions → Edit details…**.
2. Under **Labels**, add a label such as `Family night`, then save. Only
   administrators see labels.
3. Open **Settings → Users**, click the person and open the **Access** tab.
4. Under **Exceptions**, choose **Add** and put the label in one of the lists:
   - **Always show**: these titles appear even above the age limit. This list is
     there only when the person has a limit.
   - **Never show**: these titles are hidden, whatever their rating. This works
     without an age limit too.

   ![The Access tab of a child's profile, with an age limit by rating and a label each under Always show and Never show](../../images/guide/age-limit.webp)

5. Choose **Save**.

A label on a show covers its seasons and episodes, and one on an artist covers
their albums. A title with labels from both lists is hidden. Audiobooks can't be
labeled: to keep some from a profile without a limit, put them in a library of
their own and [leave it out](people.md#choose-the-libraries-someone-sees).

## Keep children in their own profile

- Give the adults' profiles a [PIN](people.md#set-or-remove-a-pin). The TV apps
  open on the profile used last. If that profile has a PIN, they ask "Who's
  watching?" first.
- Leave the child's own profile without a PIN, so they can open it themselves.

Pley has no bedtimes and no limits on watching time. To see what a child watched, look
at **Recently played** in **Settings → Dashboard**.

## Live TV and requests

Channels have no age ratings, so profiles with an age limit don't get Live TV.
To allow it for all of them, turn on **Settings → Live TV → Options → Profiles
with an age limit**. To allow it for one person, choose **Always** beside their
name under **People**, on the same page.

Setting an age limit also changes **Requests** to **May not ask**, unless the
person's requests are approved as asked. To let them ask anyway, change it back on the
**Access** tab. Discover then leaves out titles above the limit. See
[Requests](../watch/requests.md).

## If it doesn't work

| What you see | What to do |
|---|---|
| Most movies are missing | They have no rating. [Add ratings](#add-ratings-to-your-movies) |
| All shows are missing | Shows from TVmaze have no rating. Set **Settings → Metadata → TV shows** to **Automatic** |
| Audiobooks are missing | They're hidden from every profile with an age limit |
| The child still sees a title | Look at its **Content rating**: it may be lower than you expect. Correct it, or add a **Never show** label |
| You can't switch to a teenager's profile | It sees more than yours and has neither PIN nor password: [give it a PIN](people.md#set-or-remove-a-pin) |
