# Website design (draft)

**Looking for feedback. Nothing here is final, and the real site isn't started.** The prototype in
[`prototype/`](prototype/) shows the main idea working; [its README](prototype/README.md) says how to run it.

## What to weigh in on

1. Does **[ set ]** turning the whole page into characters make you want the app, or is it a distraction?
2. Printer paper that becomes a black screen: keep it, or go another way?
3. Are the six parts right? What would you cut or add?
4. Is the live version worth it when it needs WebGPU, and other browsers get recordings instead?
5. How does the prototype run for you: which browser, which Mac, and what fps in the bottom-left corner?

## Why

One page that makes someone want Glyphpaper, then tells them how to install it. It shows what the
app does by doing it to the page itself, so nobody has to imagine it.

**Goals**

- Within seconds a visitor sees what Glyphpaper does, and the install command is always easy to find.
- Playing is one press away, and never required.
- A visitor can see their own picture in characters before installing.
- It looks like nothing else: printer paper that turns into a glowing screen.

**Not in this version:** docs or a blog, webcam mirror, typing into the page, a `curl` animation,
copying the art as text, saving a picture, other languages, app changes.

**What would make it a failure:** text that can't be read in either mode; a page that stutters or heats a
laptop; trackers or third-party requests, when the app promises none; a broken-looking page where
the live version can't run.

## Leaning towards

- A normal landing page, plus a switch that makes the whole page interactive.
- The painted-figure video, which is cleared to publish.
- Plain HTML, CSS and JavaScript in `site/`, using the app's shader, with the six parts below.
- The prototype's **[ set ]** / **[ stop ]** switch and printer-paper look.
- Inspiration: causaprima.com (thin grid, pinned feature switcher, giant footer name).

## Approaches considered

- **Plain files (preferred).** One page, nothing to install or update, and proven by the prototype.
  Less handy if the site grows to many pages.
- **Astro.** Good for docs or a blog; a toolchain one page doesn't need.
- **The Rust renderer compiled for the browser.** Closest match for visitors' photos, but the
  Mac-only parts need replacing and the download grows. Most work.

## The look

- **Paper:** `#f7fbf7` sheets with `#dff1e4` bars every three rows, punched edges, ink `#14251b`, ribbon
  magenta `#a8127a` for things you can press.
- **Screen:** black, with the banner's cyan → white → magenta across headlines, pale green text.
- **Type:** PT Mono, regular and bold. Everything sits on one grid of character cells (9 × 19 px).
- **Two character sizes:** small text keeps full cells, so each letter is one character and stays
  readable; pictures and headlines use half-size cells.
- Labels use the app's words and lowercase bracketed buttons: `[ set ]`, `[ stop ]`, `[ copy ]`.

## The page

```text
 @ glyphpaper                      [ pause ]  [ set ]   stays at the top
 ----------------------------------------------------
 1  Your wallpaper, typed out in living characters.
    what it is, brew command [ copy ]  |  the video
 2  Decode   |                      |  one line about
    Print    |  a live wallpaper    |  what it does     pinned while
    Recolor  |  doing each one      |                   you scroll
    Rest     |                      |
 3  ################ now drop yours ################    full screen,
    ####  your picture, live   [ controls panel ] ##    always black
 4  Questions
 5  Install again, requirements, links
 6  g l y p h p a p e r                                 full width, live
```

1. **Top.** As in the prototype: headline, one sentence, install command with copy, the video, and a second
   `[ set this page ]` button. On paper the video plays as normal video.
2. **What it does.** Four steps, pinned for about one screen of scrolling each. The step you reach is dark,
   the others grey; clicking one goes there. All four use our video.
   - *Decode:* the picture scrambles and locks onto another moment of the video.
   - *Print:* types `$ glyphpaper set <file>`, then prints row by row.
   - *Recolor:* picture colors, green phosphor, amber, white, in turn.
   - *Rest:* the picture holds still. "Drawing pauses while the desktop is covered."
3. **Now drop yours.** A black, full-screen live wallpaper, playing our video until someone drops a photo, GIF or
   video, or picks one with `[ choose a file ]`. A file dropped anywhere on the page lands here and
   scrolls here; the rest of the page keeps our video.
   Beside the button: "It stays in your browser. Nothing is uploaded." `[ use ours again ]` brings our video back.
   - Controls, on a solid panel laid out like the app's: **size** (fine, normal, coarse), **contrast** (0.5 to 2.5),
     **color** (from the picture, green phosphor, amber, white) and **glow** (off, crt). They change this
     part only.
4. **Questions.** Six, from `docs/FAQ.md`, shortened: Where is it after I install it? (menu bar, **@**) Which Macs?
   Is it free and safe? macOS says it can't be opened. Does it drain the battery? How do I get my
   old wallpaper back? Then a link to the full FAQ.
5. **Install again.** Command, "macOS 14 or later, Apple silicon and Intel", GitHub, releases, license.
6. **Footer.** The word glyphpaper across the full width, live.

## How set and stop behave

- **Set:** cells flip to characters, spreading from the button pressed, in about 1.5 s. **Stop** or Esc runs it
  backwards in about 0.9 s, at the same scroll position.
- While set, moving the pointer pushes characters and a click sends a ripple; they spring back.
- Links, buttons, copy, scrolling and the keyboard keep working, because the real page is still underneath.
  Hovered and focused items turn white.
- The picture in part 2, part 3 and the footer are **always characters**, on paper too, and can always be
  pushed. Set converts everything around them, including the video at the top.
- `[ pause ]` / `[ resume ]` freezes all videos and drifting, in both modes.
- Nothing is remembered between visits: the page always opens as paper.

## Visitors' files

- Photos, GIFs and videos the browser can open. Large photos are scaled down to 2048 px first. A GIF moves where the
  browser can decode its frames, otherwise its first frame shows.
- **Auto tone** is carried over from `analyze` and `combine` in `src/look.rs`: black, white and midtone levels, for photos
  from the picture, for videos from a handful of frames. Our own video uses hand-picked levels.
- The picture fills the space, cropped around its middle. The app's subject finding isn't carried over.
- A file that can't be opened gets one line: "This browser can't open that file. Try a JPG, PNG, GIF or MP4."
  Whatever was showing stays.

## Where it runs

- **Live:** needs WebGPU. Chrome and Edge; Safari 26 on macOS 26 and iOS 26; Firefox on Windows, and on Apple silicon with
  macOS 26 (per web.dev, late 2025).
- **Everywhere else**, probably including Safari on macOS 14 and 15, which Glyphpaper supports: the same paper
  page without set. Its video at the top, part 2 and the footer show recordings of our video made
  with the app: characters, Decode, Print and Recolor. Part 3 shows the characters recording and says
  which browsers can take your own file. This must look finished, not broken.
- **Phones:** one column, smaller headline, touch pushes characters without blocking scrolling. In part 2 the picture stays
  on top and the steps scroll under it. Files come from `[ choose a file ]`.
- **Reduced motion:** set and stop are instant, no scatter or drift, videos start paused.
- **Keyboard and screen readers:** real headings, text and buttons; the drawing is hidden from screen readers.
- **No JavaScript:** the paper page with its text and install command.

## Limits it must stay in

- 60 fps on an M-series MacBook at full screen. If frames run slow for two seconds, it switches to coarser
  characters by itself.
- **Zero drawing** when nothing live is on screen, the tab is hidden, or it's paused and untouched.
- No cookies, no analytics, no requests to any other site. Fonts and video are served by us.
- Readable before the video arrives: everything except video under 300 KB. The video (3.7 MB) loads after.

## Shared code and publishing

- `src/ascii.wgsl` stays the only copy of the shader. The site adds its own small shader file, and a
  publish script copies both into the uploaded folder.
- **Host:** Vercel's free plan, uploaded from the folder with its command-line tool, because Git-based publishing may not
  work with a SHA-256 repo. Check the free plan's terms and the address (`glyphpaper.vercel.app` if free) first.
  A domain can come later.
- A preview link comes first, then the real address.
- On launch, together: website link in `README.md`, `llms.txt` and the GitHub repo; `site/` in the
  layout table in `AGENTS.md`. The site serves its own `llms.txt`, and `docs/social-preview.png` as its share image.
- Work happens on a branch with a pull request. No app release is
  needed, because the app doesn't change.
- The prototype in `site/prototype/` is deleted. The real site is written fresh, borrowing what worked.

## How we'll know it works

- Every part in both modes, by eye, at phone, laptop and full-screen sizes, in Chrome and Safari 26, plus one browser
  without WebGPU. Firefox if available.
- Auto tone gives the same levels as the app on the same three pictures (an automatic check).
- The combined shader compiles, checked on every pull request, so an app change can't silently break the site.
- Drawing really stops when it should (frame counter). No outside requests (network log).
- Dropping a photo, a GIF, a video, a huge photo and a non-picture.

## Left to the builder

- One full-window canvas or one per live part. Either way, live parts must not swim against the page while scrolling.
- How size steps map to cells; how glow follows pushed characters.
- Exact wording of the lines not quoted here, spacing, and the pinned section's timings.
- **Font:** PT Mono is listed under the SIL Open Font License, but sources disagree. Confirm the license, for the bold
  above all, before serving it. If it isn't clean, use another openly licensed monospace with a real bold.

## What the prototype proved (2026-12-31)

- `src/ascii.wgsl` runs **unmodified** in the browser; extra shader code is appended to it.
- Chromium on an M3 MacBook: steady 60 fps at 1440 × 900 (30,720 characters) with the cat clip. With the painted
  figure, 38 fps seen once and not explained; per-frame work measured about 1.6 ms script and 5 ms GPU, the same
  playing or paused. **Needs rechecking in a normal browser window.**
- Zero frames after stop. Untested: Safari, Firefox, phones, reduced motion.
- Video: 736 × 414, 46.6 s, no sound. Levels used: black .13, white .8, gamma .9.

**Gotchas:** `from` is reserved in WGSL. A window out of view throttles `requestAnimationFrame` to 0–1 fps.
Python's simple server can't seek video.
