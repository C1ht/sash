# Software online: ratings, reviews and screenshots (investigation, 2026-12-14)

The owner asked for ratings, screenshots and descriptions in Software, "okay if you
need more than before", with a way to turn it all off under Privacy in Settings. Today
CLAUDE.md ("Software") says: no network besides flatpak's own, no Flathub web API, no
ratings or reviews, no screenshots. Nothing is built; this needs the owner's answers.

## What is already there

- **Descriptions:** already shown on an app's page, from the local AppStream catalogue
  (~/.local/share/flatpak/appstream/flathub/…). So are the developer, the licence, the
  categories, the last release and Flathub's "verified". Nothing to fetch.
- **Screenshots:** the catalogue already lists them, but only as links. 11,472
  screenshots in 4,872 apps (measured on this machine). Each comes in several sizes,
  for example a 224 x 363 thumbnail and the original. 49,101 of 49,159 image links are
  on dl.flathub.org, the same server flatpak downloads apps from; a few apps link to
  their own sites (github.com, winehq.org and others).
- **Ratings and reviews:** Flathub has none. The usual source is the Open Desktop
  Ratings Service (odrs.gnome.org), which GNOME Software uses. Checked today:
  - `GET /1.0/reviews/api/ratings`: the star counts of every app in one file (about
    2 MB, 10,828 apps), e.g. `{"star1": 90, …, "star5": 113, "total": 276}`.
    Fetching it says nothing about which apps the user looks at.
  - `POST /1.0/reviews/api/fetch`: an app's written reviews (summary, text, stars,
    author's display name, date, version). It needs the app id and a "user hash"; a
    random hash, new each time, works. The server then learns which app is being looked
    at, and the user's IP address.

## What it would do (proposed)

| | Fetched from | When | What the server learns |
|---|---|---|---|
| Star ratings | odrs.gnome.org (the all-apps file) | at most once a day, while Software is open | the IP address |
| Screenshots | dl.flathub.org only (other hosts skipped) | when an app's page is opened | the IP address and the app looked at (as when installing it) |
| Written reviews | odrs.gnome.org | when an app's page is opened | the IP address and the app looked at |

- **Ratings:** stars and their number on the tiles and the app page (the average of
  star1..star5, star0 ignored).
- **Screenshots:** a row on the app page; the thumbnail first, a larger one when one is
  opened; no captions beyond the English one.
- **Reviews:** the newest few on the app page, read only. No writing reviews, no voting,
  no reporting: those need the hash kept, so the server could link them to one user.
- **One switch turns all of it off** (Settings > Privacy, and on Software's own page).
  Off: nothing is fetched, nothing online is shown, and what was cached is deleted.
- **How it fetches:** on Software's worker thread, through /usr/bin/curl by absolute
  path (as flatpak and wpctl are run): `--proto =https`, no redirects to other hosts, a
  time limit, a size limit (ratings 8 MiB, an image 4 MiB, reviews 256 KiB). No new
  crate for HTTP, but the .deb would depend on curl.
- **Untrusted:** reviews and names are client text (never logged or recorded, no markup).
  Images go through the existing PNG and JPEG decoders, with a pixel cap. The JSON needs
  a parser, see question 4.
- **Cache:** ~/.cache/sash/software/, mode 0700: the ratings file, and screenshots up to
  64 MiB, the oldest deleted first. Reviews are not kept on disk.
- **Tests:** a stand-in server on localhost (never the real servers): the switch off
  makes no request; caps, broken JSON and images, slow and refused answers.

## Questions for the owner

1. **The network.** Software contacts odrs.gnome.org (ratings, reviews) and
   dl.flathub.org (screenshots), as in the table. Is that acceptable? Reviews tell
   odrs.gnome.org which app is being looked at; ratings alone do not. Option: ratings and
   screenshots only, no written reviews.
2. **The setting.** A new entry on the closed settings list, e.g. `software.online`
   ("Ratings, reviews and screenshots"), shown in Settings > Privacy. On or off by
   default? Recommended: on, with one line under it saying what is contacted.
3. **HTTP.** /usr/bin/curl by absolute path (no new crate; the .deb would depend on
   curl), or the crates ureq and rustls (more code in Sash, no curl)? Recommended: curl.
4. **JSON.** The ratings and reviews come as JSON. Add serde_json as a dependency
   (MIT or Apache-2.0, widely used), or a small parser of our own with caps?
   Recommended: serde_json.
5. **Screenshots from other hosts** (58 of 49,159 images): skipped, as proposed, or
   fetched too?
6. **CLAUDE.md.** The Software section's "No network besides flatpak's own … no ratings or
   reviews, no screenshots" would change to the above.

## Answers and as built (2026-12-14)

The owner: 1 yes (the network is fine, provided it can be turned off completely); 2 on
by default; 3 crates rather than curl; 4 serde_json; 5 other hosts skipped; 6 CLAUDE.md
changed ("Software may use the network when it enhances the experience, provided all
of it can be turned off completely in Settings").

Differences from the proposal, as built (details in docs/plan.md, "Software online"):
ureq and rustls instead of curl; the system's certificates through rustls-native-certs;
a request's time limit 20 s; the switch is in Settings > Privacy only (Software's role
cannot change a setting), and Software fetches nothing until its settings arrive and
say on; reviews open from a button in the ratings card (the mockup's "Write a review"
place), because the page does not scroll; screenshots are fitted, not cropped, and a
short window gets a compact card.
