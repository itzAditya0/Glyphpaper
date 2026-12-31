# Website prototype

A throwaway to judge the idea in [`../DESIGN.md`](../DESIGN.md), not the start of the real site.

From the root of the repository:

```sh
python3 -m http.server 4173 --bind 127.0.0.1
```

Then open <http://localhost:4173/site/prototype/> in a current Chrome or Edge, or Safari 26 on macOS 26. (Only
Chromium has been tried so far.) Opening `index.html` directly won't work: the page loads the app's own shader from `/src/ascii.wgsl`.

Things to try:

1. Press **[ set ]**. The page turns into characters, spreading from the button.
2. Sweep the pointer across the headline, and click anywhere for a ripple.
3. Scroll, and press **[ copy ]**: the page still works underneath.
4. Press **[ stop ]** or Esc to get the page back.

The frame rate shows in the bottom-left corner while the page is set.
